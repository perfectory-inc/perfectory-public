import { Text } from "./Text";

/** 하지 못했다는 말 아래의 작은 한 줄. 문의할 때 이 번호를 말하면 그 요청의 기록을 바로 찾는다. */
export function ErrorNumber({ number }: { number: string }) {
  return (
    <>
      <br />
      <Text typography="caption">오류 번호 {number}</Text>
    </>
  );
}
