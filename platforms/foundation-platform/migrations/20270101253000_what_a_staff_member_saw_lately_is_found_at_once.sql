-- Each look of a staff member asks whom they saw in the last day (foundation-member-api staff.rs).
SET LOCAL lock_timeout = '10s';

CREATE INDEX audit_event_staff_saw ON member.audit_event (actor_subject, occurred_at) WHERE action LIKE 'staff.%';
