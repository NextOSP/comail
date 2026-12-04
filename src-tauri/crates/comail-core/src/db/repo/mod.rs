pub mod accounts;
pub mod actions;
pub mod ai_usage;
pub mod assistant;
pub mod caldav;
pub mod calendar;
pub mod carddav;
pub mod contacts;
pub mod counts;
pub mod email_stats;
pub mod embeddings;
pub mod folders;
pub mod follow_ups;
pub mod labels;
pub mod messages;
pub mod notifications;
pub mod search;
pub mod search_history;
pub mod settings;
pub mod snippets;
pub mod snoozes;
pub mod splits;
pub mod subscriptions;
pub mod sync_failures;
pub mod threads;

use crate::models::Address;

pub(crate) fn parse_addrs(json: &str) -> Vec<Address> {
    serde_json::from_str(json).unwrap_or_default()
}
