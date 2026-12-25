-- A company's agent (회사 담당자, not its 대표) claims its business with a power of attorney (위임장) and the 대표's seal
-- certificate (인감증명서), and staff check them (verification brief 12.0z, owner 2026-12-02): the tax office is asked
-- with the 대표's name the agent gives, and a confirmed claim waits for staff (delegated) in the queue every claim left
-- to staff waits in. The photos are member documents kept beside the member's key (member.broker_document, as the old
-- Gongzzang's documents are), so the erasure run deletes them with the member.

ALTER TABLE member.business_claim
    ADD COLUMN power_of_attorney uuid REFERENCES member.broker_document (document_id),
    ADD COLUMN seal_certificate uuid REFERENCES member.broker_document (document_id),
    ADD CONSTRAINT an_agent_brings_both_documents CHECK ((power_of_attorney IS NULL) = (seal_certificate IS NULL));

-- A widening, not a contract step: every row the old check accepted, this accepts.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.business_claim_decision
    DROP CONSTRAINT business_claim_decision_outcome_check,
    ADD CONSTRAINT business_claim_decision_outcome_check
        CHECK (outcome IN ('joined', 'broker_office', 'represented', 'address_unchecked', 'named_in_building', 'delegated'));
