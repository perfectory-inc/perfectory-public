"use client";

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

/** 로그인하면 보던 주소로 돌아온다. */
const signIn = () => window.location.assign(`/auth/login?to=${encodeURIComponent(window.location.pathname + window.location.search)}`);

export function SignIn() {
  return (
    <Gate
      title="더니어"
      description="직원 통합 콘솔"
      action={
        <Button size="xl" block onPress={signIn}>
          로그인
        </Button>
      }
    />
  );
}

export function SignInFailed() {
  return (
    <Gate
      urgent
      title="로그인하지 못했습니다"
      description="시간이 지났거나 다른 창에서 이미 로그인했을 수 있습니다. 처음부터 다시 로그인해 주세요."
      action={
        <Button size="xl" block onPress={() => window.location.assign("/auth/login")}>
          다시 로그인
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
      title="로그아웃됐습니다"
      description="로그인은 12시간 동안 이어집니다. 새 창에서 로그인하고 돌아오면 쓰던 내용이 그대로 있습니다."
      action={
        <Button size="xl" block onPress={() => window.open("/auth/login", "_blank", "noopener")}>
          새 창에서 로그인
        </Button>
      }
    />
  );
}
