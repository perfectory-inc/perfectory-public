SELECT DISTINCT trim(units.pnu, ' ') AS pnu
FROM units
WHERE trim(units.pnu, ' ') <> ''
