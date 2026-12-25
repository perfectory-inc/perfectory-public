import { Button, Card, Text } from "@perfectory/ui";
import type { ReactNode } from "react";
import "./gate.css";

/** 로그인 앞에 서는 화면 하나: 가운데에 까닭과 할 일 하나. */
export function Gate({ title, description, urgent, action }: { title: string; description: string; urgent?: boolean; action: ReactNode }) {
  return (
    <main className="gate">
      <Card gap="24" as="div">
        <div className="gate__words" role={urgent ? "alert" : undefined}>
          <Text as="h1" typography="title">
            {title}
          </Text>
          <Text as="p" typography="body-small" color="secondary">
            {description}
          </Text>
        </div>
        {action}
      </Card>
    </main>
  );
}

export function SignIn() {
  return (
    <Gate
      title="더니어"
      description="직원 통합 콘솔"
      action={
        <Button size="xl" block onPress={() => window.location.assign("/auth/login")}>
          로그인
        </Button>
      }
    />
  );
}

/** 로그인이 끝나면 화면 대신 선다. 같은 사람이 돌아오면 뒤의 화면이 그대로 다시 나온다. */
export function SignedOut() {
  return (
    <Gate
      urgent
      title="로그아웃됐어요"
      description="로그인은 12시간 동안 이어져요. 새 창에서 로그인하고 돌아오면 쓰던 내용이 그대로 있어요."
      action={
        <Button size="xl" block onPress={() => window.open("/auth/login", "_blank", "noopener")}>
          새 창에서 로그인
        </Button>
      }
    />
  );
}
