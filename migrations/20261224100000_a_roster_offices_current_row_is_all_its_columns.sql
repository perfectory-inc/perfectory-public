-- A roster office's current rows are a set (its silver contract's key), and the index that keeps one copy of each row
-- hashed only the columns the office had then: two rows that differ only in a column added since (an address, a
-- representative, a phone, a place) collided, and the load that copies them failed. Each copy is now every column,
-- joined with || (concat_ws is not IMMUTABLE, and an index refuses it: 42P17).
DROP INDEX member.real_estate_broker_office_current_row;

CREATE UNIQUE INDEX real_estate_broker_office_current_row
    ON member.real_estate_broker_office (
        sigungu_code,
        registration_no,
        md5(coalesce(office_name, E'\N') || E'\t' || coalesce(status_code, E'\N') || E'\t'
            || coalesce(status_name, E'\N') || E'\t' || coalesce(data_reference_date, E'\N') || E'\t'
            || coalesce(representative_name, E'\N') || E'\t' || coalesce(phone_number, E'\N') || E'\t'
            || coalesce(jibun_address, E'\N') || E'\t' || coalesce(road_address, E'\N') || E'\t'
            || coalesce(pnu, E'\N') || E'\t' || coalesce(place_id, E'\N') || E'\t'
            || coalesce(address_unit, E'\N') || E'\t' || coalesce(place_unresolved_reason, E'\N'))
    )
    WHERE retired_by_load_id IS NULL;
