-- Phase C.2 pollution guards: explicit rules are stored apart from descriptive facts.
-- 'fact' statements describe the code; 'rule' statements are directives recorded on purpose.
ALTER TABLE facts ADD COLUMN kind TEXT NOT NULL DEFAULT 'fact';
