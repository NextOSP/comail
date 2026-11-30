-- NULL until the collection advertises its DAV scheduling capabilities.
ALTER TABLE calendars ADD COLUMN auto_schedules INTEGER;
