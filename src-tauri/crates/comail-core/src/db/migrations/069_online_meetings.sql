-- The meeting service behind an event ('teams' | 'zoom') and that service's
-- own id for it (Zoom only; Microsoft keeps the meeting on the event itself).
-- 'teams' with no join_url means Outlook has not made the link yet.
ALTER TABLE calendar_events ADD COLUMN meeting_provider TEXT;
ALTER TABLE calendar_events ADD COLUMN meeting_ref TEXT;
