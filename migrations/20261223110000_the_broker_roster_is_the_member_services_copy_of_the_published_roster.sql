-- The broker roster a sign-up is checked against is read by the member service alone, so it lives in the member
-- service's schema (scale-ledger S82: every service reads only its own schema): the roster lane loads the member
-- service's copy of the published roster (silver.real_estate_broker_office and _member), as a data platform fills a
-- service's read store. The tables move whole, rows, identities and indexes with them; nothing is reloaded.
-- squawk's ban-set-schema: the readers (the member API, the roster lane) move to member in this same change.
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.real_estate_broker_lookup_load SET SCHEMA member;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.real_estate_broker_office SET SCHEMA member;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.real_estate_broker_member SET SCHEMA member;
