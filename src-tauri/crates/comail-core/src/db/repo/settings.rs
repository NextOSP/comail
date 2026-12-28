use crate::error::Result;
use crate::models::Settings;
use rusqlite::{Connection, OptionalExtension, params};

pub fn get(conn: &Connection) -> Result<Settings> {
    let json: Option<String> = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = 'settings'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let mut settings: Settings = json
        .as_deref()
        .and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or_default();
    // `soundEnabled` used to cover the send sound too; a blob saved before the
    // separate `sendSoundEnabled` existed keeps the user's earlier choice.
    if json.as_deref().is_some_and(lacks_send_sound) {
        settings.send_sound_enabled = settings.sound_enabled;
    }
    // Fold any legacy plain-text signatures into the rich model. Migrated data is
    // persisted on the next `set()`.
    settings.migrate_signatures();
    settings.migrate_themes();
    Ok(settings)
}

/// True when a stored settings blob predates the `sendSoundEnabled` field.
fn lacks_send_sound(json: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Probe {
        #[serde(rename = "sendSoundEnabled")]
        send_sound_enabled: Option<serde::de::IgnoredAny>,
    }
    serde_json::from_str::<Probe>(json).is_ok_and(|p| p.send_sound_enabled.is_none())
}

pub fn set(conn: &Connection, settings: &Settings) -> Result<()> {
    conn.execute(
        "INSERT INTO app_settings (key, value) VALUES ('settings', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![serde_json::to_string(settings)?],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testutil;

    #[test]
    fn defaults_when_unset_and_roundtrip() {
        let c = testutil::conn();
        let d = get(&c).unwrap();
        assert!(!d.load_remote_images);
        assert!(d.notifications_enabled);
        assert!(d.auto_advance);
        assert_eq!(d.undo_send_seconds, 3);
        assert!(d.auto_labels_enabled);
        assert!(!d.show_gmail_label_tabs);
        assert_eq!(d.calendar_week_start, "monday");
        assert_eq!(d.inbox_ui, "classic");
        assert!(d.show_sender_photos);
        assert!(d.show_message_previews);
        assert_eq!(d.accent_color, "violet");
        assert_eq!(d.font_family, "");
        assert_eq!(d.zoom_percent, 100);
        assert!(!d.higher_dark_contrast);

        let mut s = d.clone();
        s.theme = "carbon".into();
        s.zoom_percent = 125;
        s.higher_dark_contrast = true;
        s.show_gmail_label_tabs = true;
        s.calendar_week_start = "sunday".into();
        s.inbox_ui = "avatar".into();
        s.show_sender_photos = false;
        s.show_message_previews = false;
        s.notifications_enabled = false;
        s.signature_list.push(crate::models::Signature {
            id: "a".into(),
            account_id: 1,
            name: "Work".into(),
            html: "<b>Dean</b>".into(),
        });
        s.signature_defaults.insert(
            "1".into(),
            crate::models::SignatureDefaults {
                new_id: Some("a".into()),
                reply_id: None,
            },
        );
        s.ai_automation_rules.push(crate::models::AiAutomationRule {
            id: "invoice".into(),
            name: "Invoices".into(),
            source_prompt: "For vendor invoices, move to Important".into(),
            instruction: "It is a vendor invoice".into(),
            enabled: true,
            condition: None,
            min_confidence: None,
            read_body: false,
            actions: vec![crate::models::AiAutomationAction {
                kind: "route_to".into(),
                value: "important".into(),
            }],
        });
        set(&c, &s).unwrap();

        let back = get(&c).unwrap();
        assert_eq!(back.theme, "carbon");
        assert_eq!(back.zoom_percent, 125);
        assert!(back.higher_dark_contrast);
        assert!(back.show_gmail_label_tabs);
        assert_eq!(back.calendar_week_start, "sunday");
        assert_eq!(back.inbox_ui, "avatar");
        assert!(!back.show_sender_photos);
        assert!(!back.show_message_previews);
        assert!(!back.notifications_enabled);
        assert_eq!(back.signature_list.len(), 1);
        assert_eq!(back.signature_list[0].html, "<b>Dean</b>");
        assert_eq!(back.ai_automation_rules, s.ai_automation_rules);
        assert_eq!(
            back.signature_defaults
                .get("1")
                .and_then(|d| d.new_id.as_deref()),
            Some("a")
        );
    }

    /// A legacy plain-text `signatures` blob is folded into the rich model on
    /// read: one named signature per account, set as both new and reply default.
    #[test]
    fn legacy_signatures_migrate_on_read() {
        let c = testutil::conn();
        c.execute(
            "INSERT INTO app_settings (key, value) VALUES ('settings',
             '{\"theme\":\"snow\",\"undoSendSeconds\":10,\"loadRemoteImages\":false,\"signatures\":{\"1\":\"Best,\\nDean\"}}')",
            [],
        )
        .unwrap();
        let s = get(&c).unwrap();
        assert!(s.signatures.is_empty(), "legacy field cleared after fold");
        assert_eq!(s.signature_list.len(), 1);
        let sig = &s.signature_list[0];
        assert_eq!(sig.account_id, 1);
        assert_eq!(sig.html, "Best,<br>Dean");
        let def = s.signature_defaults.get("1").unwrap();
        assert_eq!(def.new_id.as_deref(), Some(sig.id.as_str()));
        assert_eq!(def.reply_id.as_deref(), Some(sig.id.as_str()));
    }

    /// The retired "holiday" theme reads back as Snow, globally and per account.
    #[test]
    fn holiday_theme_migrates_to_snow() {
        let c = testutil::conn();
        c.execute(
            "INSERT INTO app_settings (key, value) VALUES ('settings',
             '{\"theme\":\"holiday\",\"undoSendSeconds\":10,\"loadRemoteImages\":false,\"accountThemes\":{\"1\":\"holiday\",\"2\":\"carbon\"}}')",
            [],
        )
        .unwrap();
        let s = get(&c).unwrap();
        assert_eq!(s.theme, "snow");
        assert_eq!(s.account_themes.get("1").map(String::as_str), Some("snow"));
        assert_eq!(
            s.account_themes.get("2").map(String::as_str),
            Some("carbon")
        );
        assert_eq!(s.accent_color, "violet");
    }

    /// The send sound used to follow `soundEnabled`; older blobs keep that
    /// choice, newer blobs keep the two switches independent.
    #[test]
    fn send_sound_inherits_the_old_combined_switch() {
        let c = testutil::conn();
        let put = |blob: &str| {
            c.execute(
                "INSERT INTO app_settings (key, value) VALUES ('settings', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![blob],
            )
            .unwrap();
        };
        put(
            r#"{"theme":"snow","undoSendSeconds":5,"loadRemoteImages":false,"soundEnabled":false}"#,
        );
        let s = get(&c).unwrap();
        assert!(!s.sound_enabled);
        assert!(!s.send_sound_enabled);
        assert!(!s.notification_body_excerpt);

        put(r#"{"theme":"snow","undoSendSeconds":5,"loadRemoteImages":false}"#);
        let s = get(&c).unwrap();
        assert!(s.sound_enabled && s.send_sound_enabled);

        let mut s = get(&c).unwrap();
        s.sound_enabled = false;
        s.send_sound_enabled = true;
        s.notification_body_excerpt = true;
        set(&c, &s).unwrap();
        let back = get(&c).unwrap();
        assert!(!back.sound_enabled);
        assert!(back.send_sound_enabled);
        assert!(back.notification_body_excerpt);
    }

    #[test]
    fn missing_remote_image_setting_preserves_other_preferences() {
        let c = testutil::conn();
        c.execute(
            "INSERT INTO app_settings (key, value) VALUES ('settings', ?1)",
            [r#"{"theme":"snow","undoSendSeconds":20}"#],
        )
        .unwrap();
        let settings = get(&c).unwrap();
        assert!(!settings.load_remote_images);
        assert_eq!(settings.undo_send_seconds, 20);
    }

    /// Blobs written before new fields existed must deserialize with defaults.
    #[test]
    fn old_blob_gets_field_defaults() {
        let c = testutil::conn();
        c.execute(
            "INSERT INTO app_settings (key, value) VALUES ('settings',
             '{\"theme\":\"snow\",\"undoSendSeconds\":20,\"loadRemoteImages\":true}')",
            [],
        )
        .unwrap();
        let s = get(&c).unwrap();
        assert_eq!(s.theme, "snow");
        assert_eq!(s.undo_send_seconds, 20);
        assert_eq!(s.zoom_percent, 100);
        assert!(!s.higher_dark_contrast);
        assert!(s.load_remote_images);
        assert_eq!(s.calendar_week_start, "monday");
        assert_eq!(s.inbox_ui, "classic");
        assert!(s.show_sender_photos);
        assert!(s.show_message_previews);
        // serde defaults for everything added since
        assert!(s.notifications_enabled);
        assert!(s.auto_advance);
        assert!(s.auto_labels_enabled);
        assert!(s.ai_automation_rules.is_empty());
        assert!(s.signatures.is_empty());
        assert!(s.ai_zero_retention);
        assert!(s.ai_quick_replies);
    }
}
