-- The land of each building register: its 대지 and the 부속지번 the register names, each parcel once, and their area.
-- The one definition: the data API runs it for one parcel over the served documents, and the lane that writes the
-- value into a document runs it over the tables. It reads, all with today's PNUs (areas as DECIMAL, so a sum is exact):
--   site_links(mgmt_key, register_kind_name, site_pnu, attached_pnu)  one row a 부속지번; no PNU where none is written
--   site_cut(site_pnu)                    parcels whose links were not all read
--   site_lots(pnu, live, registry_gone, area_m2)
--   site_merges(pnu, reason)              the 합병 sentences (reason code 30) of parcels that stand today
--   site_recaps(site_pnu, plot_area_m2)   the 총괄표제부 on a parcel
-- A merged parcel is part of another one already, so it counts for nothing. That is all a sentence is read for: no
-- history is linked by it. A parcel no record explains leaves the area empty, never short.
WITH registers AS (
  SELECT
    mgmt_key,
    site_pnu,
    min(register_kind_name) AS register_kind_name,
    bool_or(attached_pnu IS NULL OR site_pnu IS NULL) AS unnamed
  FROM site_links
  GROUP BY mgmt_key, site_pnu
),
lots AS (
  SELECT DISTINCT mgmt_key, site_pnu, site_pnu AS pnu, 'site' AS role
  FROM registers
  WHERE site_pnu IS NOT NULL
  UNION ALL
  SELECT DISTINCT mgmt_key, site_pnu, attached_pnu AS pnu, 'attached' AS role
  FROM site_links
  WHERE attached_pnu IS NOT NULL AND attached_pnu IS DISTINCT FROM site_pnu
),
-- "12-3, 산 4번과 합병": every number the sentence names, in its own 법정동. Another form names nothing.
merged_numbers AS (
  SELECT pnu, trim(unnest(string_split(regexp_extract(trim(reason), '^(.+?) ?번과 합병$', 1), ','))) AS jibun
  FROM site_merges
),
merged AS (
  SELECT
    pnu AS into_pnu,
    left(pnu, 10) || (CASE WHEN form.mountain = '산' THEN '2' ELSE '1' END)
      || lpad(form.main, 4, '0') || lpad(form.sub, 4, '0') AS pnu
  FROM (
    SELECT
      pnu,
      regexp_extract(jibun, '^(산)? ?([0-9]{1,4})(-([0-9]{1,4}))?$', ['mountain', 'main', 'dash', 'sub']) AS form
    FROM merged_numbers
  )
  WHERE form.main <> ''
),
merged_lots AS (
  SELECT DISTINCT lots.mgmt_key, lots.site_pnu, merged.pnu
  FROM merged JOIN lots ON lots.pnu = merged.into_pnu
),
judged AS (
  SELECT
    lots.*,
    CASE
      WHEN site_lots.live THEN 'live'
      WHEN site_lots.registry_gone OR merged_lots.pnu IS NOT NULL THEN 'gone'
      ELSE 'unknown'
    END AS state,
    CASE
      WHEN site_lots.live THEN NULL
      WHEN site_lots.registry_gone THEN 'registry'
      WHEN merged_lots.pnu IS NOT NULL THEN 'merger'
    END AS gone_by,
    CASE WHEN site_lots.live THEN nullif(site_lots.area_m2, 0) END AS area_m2
  FROM lots
  LEFT JOIN site_lots ON site_lots.pnu = lots.pnu
  LEFT JOIN merged_lots
    ON merged_lots.pnu = lots.pnu
    AND merged_lots.mgmt_key IS NOT DISTINCT FROM lots.mgmt_key
    AND merged_lots.site_pnu IS NOT DISTINCT FROM lots.site_pnu
),
summed AS (
  SELECT
    mgmt_key,
    site_pnu,
    bool_or(state = 'unknown') AS lot_unknown,
    bool_or(state = 'live' AND area_m2 IS NULL) AS lot_without_area,
    sum(area_m2) AS land_area_m2
  FROM judged
  GROUP BY mgmt_key, site_pnu
),
told AS (
  SELECT
    registers.*,
    summed.land_area_m2,
    CASE
      WHEN registers.site_pnu IN (SELECT site_pnu FROM site_cut) THEN 'truncated'
      WHEN registers.unnamed THEN 'lot_without_pnu'
      WHEN summed.lot_unknown THEN 'lot_unknown'
      WHEN summed.lot_without_area THEN 'lot_without_area'
    END AS land_area_unknown_reason
  FROM registers
  JOIN summed
    ON summed.mgmt_key IS NOT DISTINCT FROM registers.mgmt_key
    AND summed.site_pnu IS NOT DISTINCT FROM registers.site_pnu
),
-- A 총괄표제부 is told by its parcel, so two on one parcel name neither.
recaps AS (
  SELECT site_pnu, any_value(plot_area_m2) AS plot_area_m2
  FROM site_recaps
  GROUP BY site_pnu
  HAVING count(*) = 1
)
SELECT
  told.mgmt_key,
  told.register_kind_name,
  told.site_pnu,
  CASE WHEN told.land_area_unknown_reason IS NULL THEN told.land_area_m2 END::DOUBLE AS land_area_m2,
  told.land_area_unknown_reason,
  CASE WHEN told.register_kind_name = '총괄표제부' THEN nullif(recaps.plot_area_m2, 0) END::DOUBLE AS register_plot_area_m2,
  judged.pnu,
  judged.role,
  judged.state,
  judged.gone_by,
  judged.area_m2::DOUBLE AS area_m2
FROM told
JOIN judged
  ON judged.mgmt_key IS NOT DISTINCT FROM told.mgmt_key
  AND judged.site_pnu IS NOT DISTINCT FROM told.site_pnu
LEFT JOIN recaps ON recaps.site_pnu = told.site_pnu
ORDER BY told.mgmt_key, told.site_pnu, judged.role DESC, judged.pnu;
