import { Result, TextButton } from "@perfectory/ui";

export default function NotFound() {
  return <Result title="없는 주소예요" action={<TextButton href="/">처음으로</TextButton>} />;
}
