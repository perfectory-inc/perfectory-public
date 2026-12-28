-- The heads of the tables the load's offices were placed through and the rule that placed them (place_follow.rs), null
-- before this. The next load that reads others places every office again.
SET LOCAL lock_timeout = '10s';

ALTER TABLE member.real_estate_broker_lookup_load ADD COLUMN place_inputs text;
