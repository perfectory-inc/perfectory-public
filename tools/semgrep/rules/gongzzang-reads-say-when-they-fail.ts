// Fixture for tools/semgrep/rules/gongzzang-reads-say-when-they-fail.yml (`opengrep scan --test`). Not compiled.

function Silent({ id }: { id: string | null }) {
  // ruleid: gongzzang-reads-say-when-they-fail
  const parcel = useQuery(parcelQuery(id));
  // ruleid: gongzzang-reads-say-when-they-fail
  const { data = [] } = useQuery<Membership[]>({ ...myMembershipsOptions() });
  // ruleid: gongzzang-reads-say-when-they-fail
  const all = useQueries({ queries: [parcelQuery(id)] });
  // ruleid: gongzzang-reads-say-when-they-fail
  const pages = useInfiniteQuery(dealsQuery);
  // ruleid: gongzzang-reads-say-when-they-fail
  const suspended = useSuspenseQuery(parcelQuery(id));
  // ruleid: gongzzang-reads-say-when-they-fail
  const whole = query.useQuery(parcelQuery(id));
  // ruleid: gongzzang-reads-say-when-they-fail
  const asked = useRead({ ...parcelQuery(id), enabled: id !== null });
  // ruleid: gongzzang-reads-say-when-they-fail
  const kept = useReads(ids.map((one) => ({ ...parcelQuery(one), enabled: one !== id })));
  return [parcel, data, all, pages, suspended, whole, asked, kept];
}

// ruleid: gongzzang-reads-say-when-they-fail
const named = queryOptions({ queryKey: ["parcel"], queryFn: read, enabled: false });

function Said({ id }: { id: string | null }) {
  // ok: gongzzang-reads-say-when-they-fail
  const parcel = useRead(id === null ? null : parcelQuery(id));
  // ok: gongzzang-reads-say-when-they-fail
  const all = useReads(ids.map(parcelQuery));
  // ok: gongzzang-reads-say-when-they-fail
  const client = useQueryClient();
  // ok: gongzzang-reads-say-when-they-fail
  const layer = useLayer({ enabled: id !== null });
  return [parcel, all, client, layer];
}
