SELECT DISTINCT coalesce(official_pnu, trim(units.pnu, ' ')) AS pnu
FROM units LEFT JOIN relabelled ON relabelled.pnu = trim(units.pnu, ' ')
WHERE trim(units.pnu, ' ') <> ''
