# The machine of a word, as Step Functions is sent it.
variables {
  name    = "synthetic"
  word    = { takes = { to = "[0-9a-f]{10,40}" }, minutes = 15 }
  records = { bucket = "records", prefix = "said/" }
  steps = [
    { name = "Look", resource = "arn:aws:states:::aws-sdk:synthetic:look", arguments = { Name = "a" }, retry = [{ ErrorEquals = ["States.TaskFailed"] }], keep = "seen" },
    { name = "DoIt", resource = "arn:aws:states:::ecs:runTask.sync", arguments = { TaskDefinition = "family" }, retry = [], keep = null },
  ]
}

run "a_word" {
  command = plan

  # Nothing else may be handed to it, and neither who nor why may be left out.
  assert {
    condition = output.definition.States.OnlyWhatTheWordTakes.Choices[0].Condition == join("", ["{% ", join(" and ", [
      "$type($states.input) = 'object'",
      "$count($keys($states.input)[$not($ in [\"by\",\"why\",\"to\"])]) = 0",
      "$type($states.input.by) = 'string' and $length($trim($states.input.by)) > 0",
      "$type($states.input.why) = 'string' and $length($trim($states.input.why)) > 0",
      "$type($states.input.to) = 'string' and $contains($states.input.to, /^([0-9a-f]{10,40})$/)",
    ]), " %}"])
    error_message = "The machine starts on what the word does not take, or without who and why."
  }

  # Refused, or written down, done and written down: no way past a record, whatever becomes of its steps.
  assert {
    condition = output.definition.StartAt == "OnlyWhatTheWordTakes" && jsonencode({ for name, state in output.definition.States : name => compact(concat(
      [try(state.Next, ""), try(state.Default, "")], [for way in concat(try(state.Choices, []), try(state.Catch, [])) : way.Next],
      )) }) == jsonencode({
      OnlyWhatTheWordTakes = ["NotThisWord", "WriteItDown"]
      NotThisWord          = []
      WriteItDown          = ["Look"]
      Look                 = ["DoIt", "WriteTheEnd"]
      DoIt                 = ["WriteTheEnd", "WriteTheEnd"]
      WriteTheEnd          = ["WasItDone"]
      WasItDone            = ["NotDone", "Done"]
      Done                 = []
      NotDone              = []
    })
    error_message = "The machine does the word without writing it down, or ends without writing how."
  }

  assert {
    condition = alltrue([for state in [output.definition.States.WriteItDown, output.definition.States.WriteTheEnd] :
      state.Resource == "arn:aws:states:::aws-sdk:s3:putObject" && state.Arguments.Bucket == "records" && state.Arguments.IfNoneMatch == "*"
    ]) && output.definition.States.WriteItDown.Arguments.Key != output.definition.States.WriteTheEnd.Arguments.Key
    error_message = "A record may be written over another."
  }

  assert {
    condition = jsonencode([for step in [output.definition.States.Look, output.definition.States.DoIt] : [
      step.Resource, step.Arguments, step.TimeoutSeconds, step.Catch[0].ErrorEquals, try(step.Assign, null), step.Output,
      ]]) == jsonencode([
      ["arn:aws:states:::aws-sdk:synthetic:look", { Name = "a" }, 900, ["States.ALL"], { seen = "{% $states.result %}" }, "{% $states.input %}"],
      ["arn:aws:states:::ecs:runTask.sync", { TaskDefinition = "family" }, 900, ["States.ALL"], null, { done = true }],
    ])
    error_message = "A step of the word is another, runs without a limit, fails unwritten, or says it is done before the last."
  }
}
