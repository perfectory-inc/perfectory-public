# The alarms of more than one service. Each other alarm stands beside what it watches; all are made by ../alarm.

# What someone sent and we failed, whichever service it was (../service sent_failed counts it in each one's log).
module "sent_failed" {
  source = "../alarm"
  name   = "${local.project}-sent-failed"
  broken = "손님이나 직원이 보낸 것(올리기, 신청, 대화)이 실패함"
  look   = "서비스의 기록에서 level 이 ERROR 이고 message 가 request 인 줄. 길과 까닭이 적혀 있음"
  act    = "까닭을 고침. 정상으로 돌아와도 그 사람이 보낸 것은 안 들어와 있음"
  told   = "slack"
  watch = {
    of       = { namespace = "${local.project}/sent", metric = "failed", statistic = "Sum", period = 300 }
    at_least = 1
    periods  = 1
    missing  = "notBreaching"
  }
}

# The sensors that judge the data say so at the end of each judgement (orchestration/foundation_dagster/alerts.py tell_judged), once
# a minute: one that fails, its code server, the daemon that asks it or the way the log goes out, and the line stops
# (contract alarms.judging).
locals {
  judging = { for at, sensor in local.contract.alarms.judging.sensors : "judge${at}" => sensor }
}

resource "aws_cloudwatch_log_metric_filter" "judged" {
  for_each       = toset(values(local.judging))
  name           = "${local.project}-dagster-${each.key}-judged"
  log_group_name = aws_cloudwatch_log_group.dagster.name
  pattern        = "\"${local.contract.alarms.judging.says} ${each.key}\""
  metric_transformation {
    namespace = "${local.project}/dagster"
    name      = "judged-${each.key}"
    value     = "1"
  }
}

module "nobody_judges" {
  source = "../alarm"
  name   = "${local.project}-dagster-nobody-judges"
  broken = "자료를 보는 눈이 ${local.contract.alarms.judging.window_minutes}분째 감겨 있음: 자료가 늦거나 실패해도 알림이 안 감"
  look   = "밖으로 나가는 길(NAT)이 끊겼는지, Dagster 의 데몬과 코드 서버가 떠 있는지, 그다음 ${aws_cloudwatch_log_group.dagster.name} 에서 Sensor daemon caught an error for sensor 줄"
  act    = "일부러 멈춘 것이 아니면 앞 릴리스로 되돌림"
  told   = "slack"
  watch = {
    queries = merge({ value = { expression = join(" * ", [for id in keys(local.judging) : "FILL(${id}, 0)"]) } }, {
      for id, sensor in local.judging : id => { of = {
        namespace = "${local.project}/dagster", metric = aws_cloudwatch_log_metric_filter.judged[sensor].metric_transformation[0].name, statistic = "Sum", period = 300
      } }
    })
    under   = 1
    periods = local.contract.alarms.judging.window_minutes / 5
    missing = "breaching"
  }
}
