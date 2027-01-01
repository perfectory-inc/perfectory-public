-- A register's rows by the parcel each is of: `@lot@` is the place that had the number `@number@` the row is written under,
-- or, where no parcel standing today had it, that number under the code in force. A parcel gone since stays a lot, for a
-- deal may have been on it: left out, the one parcel left would look like the only one the deal could be on.
--
-- `@number@` stays as the register writes it: a masked lot is matched by the digits its number had, not by today's.
CREATE OR REPLACE TABLE @table@ AS
SELECT t.*, coalesce(n.place_id, coalesce(x.current_code, substr(t.@number@, 1, 10)) || substr(t.@number@, 11)) AS @lot@
FROM @table@ t LEFT JOIN place_numbers n ON n.pnu = t.@number@
LEFT JOIN place_remap x ON x.old_code = substr(t.@number@, 1, 10);
