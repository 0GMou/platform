-- For the exercises: what each objective gave in the last grading, as JSON, and how many hints have
-- been seen.
ALTER TABLE attempts ADD COLUMN result TEXT;
ALTER TABLE attempts ADD COLUMN hints INTEGER NOT NULL DEFAULT 0;
