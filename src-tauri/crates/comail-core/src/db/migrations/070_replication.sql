-- Bookkeeping for a mailbox that lives on a server, with copies on other
-- devices (see replication/). All of it stays empty, and no trigger exists,
-- until a host makes this database a server's or a copy.
CREATE TABLE sync_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    role TEXT NOT NULL CHECK (role IN ('server', 'replica')),
    -- Copy: its own name, and its server's (ServerInfo::server_id).
    replica TEXT,
    server TEXT,
    -- Server: names the run of sequence numbers. Copy: the one it follows.
    epoch TEXT,
    -- Server: the last number given out. Copy: how far it has pulled.
    seq INTEGER NOT NULL DEFAULT 0,
    -- Server: deletions up to here were forgotten.
    pruned INTEGER NOT NULL DEFAULT 0,
    -- The op the current write belongs to.
    op TEXT,
    -- Copy: the last local id given out.
    next_local INTEGER NOT NULL DEFAULT 0,
    -- Copy: a complete pull is under way (see sync_seen).
    full_pull INTEGER NOT NULL DEFAULT 1
);
-- Server: the latest number of every row.
CREATE TABLE sync_changes (
    tbl TEXT NOT NULL,
    k TEXT NOT NULL,
    seq INTEGER NOT NULL,
    deleted INTEGER NOT NULL,
    PRIMARY KEY (tbl, k)
) WITHOUT ROWID;
CREATE UNIQUE INDEX idx_sync_changes_seq ON sync_changes(seq);
-- Server: ops received, with the first answer given.
CREATE TABLE sync_ops (
    id TEXT PRIMARY KEY,
    device TEXT NOT NULL,
    digest TEXT NOT NULL,
    received_at INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    touched INTEGER NOT NULL DEFAULT 0,
    result TEXT,
    -- The Zoom meeting made for it; '{}' while Zoom hasn't answered.
    zoom TEXT
) WITHOUT ROWID;
-- Copy: ops to hand over, oldest first.
CREATE TABLE sync_outbox (
    n INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    command TEXT NOT NULL,
    args TEXT NOT NULL,
    at INTEGER NOT NULL,
    base TEXT,
    creates TEXT NOT NULL DEFAULT '[]',
    -- local: being applied here. queued: ready. sent: the server may have it.
    -- answered: the server's rows are on their way. kept: done, but not backed up.
    state TEXT NOT NULL DEFAULT 'local'
        CHECK (state IN ('local', 'queued', 'sent', 'answered', 'kept')),
    touched INTEGER NOT NULL DEFAULT 0,
    seq INTEGER
);
-- The rows an op changed.
CREATE TABLE sync_touched (
    n INTEGER PRIMARY KEY,
    op TEXT NOT NULL,
    tbl TEXT NOT NULL,
    k TEXT NOT NULL,
    inserted INTEGER NOT NULL
);
CREATE INDEX idx_sync_touched_op ON sync_touched(op);
CREATE INDEX idx_sync_touched_row ON sync_touched(tbl, k);
-- Copy: the server's version of rows with unanswered ops. NULL: no such row.
CREATE TABLE sync_shadow (
    tbl TEXT NOT NULL,
    k TEXT NOT NULL,
    row TEXT,
    PRIMARY KEY (tbl, k)
) WITHOUT ROWID;
-- What ids made on a device became. On a copy, device is ''.
CREATE TABLE sync_ids (
    device TEXT NOT NULL,
    kind TEXT NOT NULL,
    local INTEGER NOT NULL,
    id INTEGER NOT NULL,
    PRIMARY KEY (device, kind, local)
) WITHOUT ROWID;
-- Server: the draft version a device last wrote. Copy (device ''): the
-- server's version it has.
CREATE TABLE sync_drafts (
    device TEXT NOT NULL,
    draft_id INTEGER NOT NULL,
    digest TEXT NOT NULL,
    PRIMARY KEY (device, draft_id)
) WITHOUT ROWID;
-- Server: when each setting was last changed.
CREATE TABLE sync_setting_times (
    name TEXT PRIMARY KEY,
    at INTEGER NOT NULL
) WITHOUT ROWID;
-- Copy: rows seen in a complete pull; the others are gone.
CREATE TABLE sync_seen (
    tbl TEXT NOT NULL,
    k TEXT NOT NULL,
    PRIMARY KEY (tbl, k)
) WITHOUT ROWID;
-- Content names of staged files.
CREATE TABLE sync_blobs (
    path TEXT PRIMARY KEY,
    blob TEXT NOT NULL,
    -- When an uploaded one was last needed; see Core::prune_blobs.
    kept_at INTEGER
) WITHOUT ROWID;
-- Copy: triggers set aside because the server already ran them.
CREATE TABLE sync_set_aside (
    name TEXT PRIMARY KEY,
    sql TEXT NOT NULL
) WITHOUT ROWID;
-- What became of a message that waited when this computer stopped relying on a
-- server: the server had accepted it and sends it, may have it because its
-- answer was lost, or never heard of it.
ALTER TABLE pending_actions ADD COLUMN left_as TEXT
    CHECK (left_as IN ('server', 'unsure', 'not_sent'));
-- How far a message's delivery is. `active` ones count before finished ones.
CREATE INDEX idx_actions_message ON pending_actions(message_id);
CREATE VIEW send_states AS
SELECT id, message_id, kind, state,
       (state IN ('pending','inflight') OR send_phase IS NOT NULL) AS active,
       CASE WHEN kind = 'file_sent' THEN 'filing'
            WHEN state = 'inflight' AND send_phase IS NOT NULL THEN 'sending'
            WHEN state = 'failed' AND left_as = 'unsure' THEN 'may_still_send'
            WHEN state = 'failed' AND left_as = 'not_sent' THEN 'not_sent'
            WHEN state = 'failed' AND send_phase = 'dispatching' THEN 'unconfirmed'
            WHEN state = 'failed' AND send_phase = 'accepted' THEN 'accepted'
            WHEN state = 'failed' OR last_error IS NOT NULL THEN 'failed'
            ELSE 'queued' END AS send_state
FROM pending_actions
WHERE kind IN ('send','file_sent') AND state IN ('pending','inflight','failed');
-- Server: a provider was asked to take this change and hasn't answered, and the
-- version whose asking is safe outside this machine (see calendar/outside.rs).
ALTER TABLE calendar_events ADD COLUMN push_asked INTEGER NOT NULL DEFAULT 0;
ALTER TABLE calendar_events ADD COLUMN push_safe INTEGER;
-- Failed attempts in a row.
ALTER TABLE calendar_events ADD COLUMN push_tries INTEGER NOT NULL DEFAULT 0;
-- What Zoom meetings have to become (see zoom_changes.rs). Not shared: only the
-- one who talks to Zoom has them.
CREATE TABLE zoom_changes (
    meeting TEXT PRIMARY KEY,
    topic TEXT,
    agenda TEXT,
    start_ms INTEGER NOT NULL DEFAULT 0,
    end_ms INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL,
    version INTEGER NOT NULL DEFAULT 1,
    tries INTEGER NOT NULL DEFAULT 0,
    next_at INTEGER NOT NULL DEFAULT 0,
    fenced INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
-- Changes a provider keeps refusing, for the person to see. Shared.
CREATE TABLE stuck_changes (
    id TEXT PRIMARY KEY,
    service TEXT NOT NULL,
    change TEXT NOT NULL,
    title TEXT,
    error TEXT NOT NULL,
    since INTEGER NOT NULL
) WITHOUT ROWID;
-- Messages that are to go out, and from where. A copy's own actions have ids
-- below 0 until the server has them.
CREATE VIEW queued_sends AS
SELECT id, message_id,
       CASE WHEN left_as = 'server' THEN 'server'
            WHEN NOT EXISTS (SELECT 1 FROM sync_state WHERE role = 'replica') THEN 'device'
            WHEN id < 0 THEN 'waiting'
            ELSE 'server' END AS send_from
FROM pending_actions
WHERE kind = 'send' AND (state IN ('pending','inflight') OR send_phase IS NOT NULL)
  AND (state <> 'failed' OR COALESCE(left_as, '') = 'server');
-- Server: computers' data on its way here (see moving/). `secrets` names what
-- still waits in the credential store.
CREATE TABLE moves (
    id TEXT PRIMARY KEY,
    computer TEXT NOT NULL,
    begun_at INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'committed', 'cancelled')),
    bundle TEXT,
    secrets TEXT NOT NULL DEFAULT '[]',
    made TEXT NOT NULL DEFAULT '{"accounts":[],"sends":{},"secrets":{}}'
) WITHOUT ROWID;
-- What to do with a message once it has arrived from the mail provider.
CREATE TABLE moved_marks (
    id INTEGER PRIMARY KEY,
    move TEXT NOT NULL,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL,
    mark TEXT NOT NULL
);
CREATE INDEX idx_moved_marks ON moved_marks(account_id, message_id);
-- Message-IDs (JSON) a moved reply answers, until the answered message is here.
ALTER TABLE drafts_meta ADD COLUMN reply_refs TEXT;
