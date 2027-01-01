# What a person says to production, once: a declared word (config/aws-platform.contract.json says.words) is one state
# machine, which writes down who says what and why, runs the word's one task, and writes down how it ended. One machine a
# word, because IAM tells machines apart and not what a machine is given: who may say a word is who may start its machine.
#
# It stands on Step Functions, S3 and ECS alone: a word is said while GitHub, Dagster or the database is down. This module
# is the machine's text; infra/aws says.tf makes the machine, its role and its task.

variable "name" {
  description = "The word, a key of says.words."
  type        = string
}

variable "word" {
  description = "The word as the contract declares it: what it takes, each a pattern of the whole value, and how long its task may run."
  type        = object({ takes = map(string), minutes = number })
}

variable "records" {
  description = "Where it is written down."
  type        = object({ bucket = string, prefix = string })
}

variable "task" {
  description = "Step Functions' arguments of runTask.sync, whose command reads what the word takes."
  type        = any
}

variable "retry" {
  description = "How a start ECS refuses is asked again."
  type        = any
}

locals {
  # `by` is who says it, as they or their door names them; CloudTrail has the session that started the machine.
  always = ["by", "why"]
  asked = concat(
    ["$type($states.input) = 'object'", "$count($keys($states.input)[$not($ in ${jsonencode(concat(local.always, keys(var.word.takes)))})]) = 0"],
    [for field in local.always : "$type($states.input.${field}) = 'string' and $length($trim($states.input.${field})) > 0"],
    [for field, pattern in var.word.takes : "$type($states.input.${field}) = 'string' and $contains($states.input.${field}, /^(${pattern})$/)"],
  )
  # In the order they were said.
  record = "'${var.records.prefix}' & $replace($states.context.Execution.StartTime, ':', '') & '-${var.name}-' & $states.context.Execution.Name"
  # Written once: the bucket takes no second object of a name (infra/aws-ci-root said.tf).
  put = { Bucket = var.records.bucket, ContentType = "application/json", IfNoneMatch = "*", ChecksumAlgorithm = "CRC32" }
}

output "definition" {
  description = "The machine, in the Amazon States Language."
  value = {
    Comment       = "${var.name}: said by a person, written down, done, and written down again."
    QueryLanguage = "JSONata"
    StartAt       = "OnlyWhatTheWordTakes"
    States = {
      OnlyWhatTheWordTakes = {
        Type    = "Choice"
        Choices = [{ Condition = "{% ${join(" and ", local.asked)} %}", Next = "WriteItDown" }]
        Default = "NotThisWord"
      }
      NotThisWord = {
        Type  = "Fail"
        Error = "NotThisWord"
        Cause = "${var.name} takes by (who says it) and why, neither empty${join("", [for field, pattern in var.word.takes : ", and ${field} (${pattern})"])}, and nothing else."
      }
      # What is not written down is not done.
      WriteItDown = {
        Type     = "Task"
        Resource = "arn:aws:states:::aws-sdk:s3:putObject"
        Arguments = merge(local.put, {
          Key  = "{% ${local.record} & '.json' %}"
          Body = { word = var.name, said = "{% $states.input %}", at = "{% $states.context.Execution.StartTime %}", execution = "{% $states.context.Execution.Id %}" }
        })
        Output = "{% $states.input %}"
        Next   = "DoIt"
      }
      DoIt = {
        Type           = "Task"
        Resource       = "arn:aws:states:::ecs:runTask.sync"
        Arguments      = var.task
        TimeoutSeconds = var.word.minutes * 60
        Retry          = var.retry
        Catch          = [{ ErrorEquals = ["States.ALL"], Output = { done = false, error = "{% $states.errorOutput.Error %}", cause = "{% $exists($states.errorOutput.Cause) ? $substring($states.errorOutput.Cause, 0, 2000) : '' %}" }, Next = "WriteTheEnd" }]
        Output         = { done = true }
        Next           = "WriteTheEnd"
      }
      WriteTheEnd = {
        Type     = "Task"
        Resource = "arn:aws:states:::aws-sdk:s3:putObject"
        Arguments = merge(local.put, {
          Key  = "{% ${local.record} & '.done.json' %}"
          Body = { word = var.name, ended = "{% $states.input %}", at = "{% $now() %}", execution = "{% $states.context.Execution.Id %}" }
        })
        Output = "{% $states.input %}"
        Next   = "WasItDone"
      }
      WasItDone = {
        Type    = "Choice"
        Choices = [{ Condition = "{% $states.input.done %}", Next = "Done" }]
        Default = "NotDone"
      }
      Done = { Type = "Succeed" }
      NotDone = {
        Type  = "Fail"
        Error = "{% $states.input.error %}"
        Cause = "{% $states.input.cause %}"
      }
    }
  }
}
