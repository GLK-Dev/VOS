-- Phase C.1 verification gate: facts carry the evidence that verified them.
-- Status lifecycle: proposed -> active (verified) -> stale (anchor changed) -> archived.
ALTER TABLE facts ADD COLUMN verification_evidence TEXT;
