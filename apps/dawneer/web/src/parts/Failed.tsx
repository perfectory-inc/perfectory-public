import { Button, Result } from "@perfectory/ui";

/** 불러오지 못한 자리: 까닭과 다시 시도. */
export function Failed({
  title,
  why,
  query,
}: {
  title: string;
  why: string;
  query: { isFetching: boolean; refetch: () => unknown };
}) {
  return (
    <Result
      failed
      title={title}
      description={why}
      action={
        <Button size="s" color="neutral" variant="weak" loading={query.isFetching} onPress={() => void query.refetch()}>
          다시 시도
        </Button>
      }
    />
  );
}
