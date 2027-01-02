# What an alarm is made of (../alarm): one that does not say who cannot do what, where to look and what to do is not planned.
mock_provider "aws" {}

variables {
  name   = "synthetic"
  broken = "손님이 아무것도 못 봄"
  look   = "기록"
  act    = "되돌림"
  told   = "slack"
  watch = {
    of      = { namespace = "synthetic", metric = "synthetic", statistic = "p95", period = 60 }
    over    = 0
    periods = 3
    missing = "notBreaching"
  }
}

run "its_words_are_its_description" {
  command = plan
  module {
    source = "../alarm"
  }
  assert {
    condition     = output.alarm.alarm_description == "손님이 아무것도 못 봄. 볼 곳: 기록. 할 일: 되돌림."
    error_message = "Slack says these words whole."
  }
  assert {
    condition = (output.alarm.extended_statistic == "p95" && output.alarm.statistic == null && output.alarm.threshold == 0
    && output.alarm.comparison_operator == "GreaterThanThreshold" && output.alarm.datapoints_to_alarm == 3)
    error_message = "A percentile is an extended statistic, and every period has to break the limit."
  }
}

run "what_the_morning_tells_begins_with_its_mark" {
  command = plan
  module {
    source = "../alarm"
  }
  variables {
    told = "morning"
  }
  assert {
    condition     = startswith(output.alarm.alarm_description, jsondecode(file("../../config/promises.contract.json")).told.mark)
    error_message = "The rule to Slack leaves it out by its mark, and the morning message finds it by the same."
  }
}

run "one_of_several_metrics_is_judged" {
  command = plan
  module {
    source = "../alarm"
  }
  variables {
    watch = {
      queries = {
        value = { expression = "a + 1" }
        a     = { of = { namespace = "synthetic", metric = "synthetic", statistic = "Sum", period = 60 } }
      }
      under   = 1
      periods = 1
      missing = "breaching"
    }
  }
  assert {
    condition     = [for query in output.alarm.metric_query : query.id if query.return_data] == ["value"]
    error_message = "The one named value."
  }
}

run "words_that_would_break_the_message_are_refused" {
  command = plan
  module {
    source = "../alarm"
  }
  variables {
    broken = "손님이 \"사진\"을 못 봄"
    look   = ""
    act    = "되돌림."
  }
  expect_failures = [var.broken, var.look, var.act]
}

run "two_limits_are_refused" {
  command = plan
  module {
    source = "../alarm"
  }
  variables {
    watch = {
      of      = { namespace = "synthetic", metric = "synthetic", statistic = "Sum", period = 60 }
      over    = 1
      under   = 1
      periods = 1
      missing = "missing"
    }
  }
  expect_failures = [var.watch]
}
