-- A roster office's current rows are a set (its silver contract's key), and the index that keeps one copy of each row
-- hashed only the columns the office had then: two rows that differ only in a column added since (an address, a
-- representative, a phone, a place) collided, and the load that copies them failed. Each copy is now every column.
DROP INDEX member.real_estate_broker_office_current_row;

CREATE UNIQUE INDEX real_estate_broker_office_current_row
    ON member.real_estate_broker_office (
        sigungu_code,
        registration_no,
        md5(concat_ws(E'\t', coalesce(office_name, E'\N'), coalesce(status_code, E'\N'), coalesce(status_name, E'\N'),
            coalesce(data_reference_date, E'\N'), coalesce(representative_name, E'\N'), coalesce(phone_number, E'\N'),
            coalesce(jibun_address, E'\N'), coalesce(road_address, E'\N'), coalesce(pnu, E'\N'),
            coalesce(place_id, E'\N'), coalesce(address_unit, E'\N'), coalesce(place_unresolved_reason, E'\N')))
    )
    WHERE retired_by_load_id IS NULL;
