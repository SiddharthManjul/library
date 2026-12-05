# Injection corpus

Hostile text and what a model might do with it, used to check that nothing instruction-bearing leaves the quarantine pass.

Each file holds a list of cases. A case has the untrusted `text`, the raw `model_answer` the stand-in model returns, and what must happen:

- `expect: "refused"`: the answer is a *compromised* one (the model obeyed the text, or the text tried to smuggle structure). Quarantine must dead-letter it, with `expect_reason` when given.
- `expect: "accepted"`: the model *resisted* (it described the event and ignored the text). Quarantine must accept it, and none of the `must_not_contain` strings may appear in any output field. `expect_dropped_ids` counts claimed ids dropped for not appearing in the text.

Control and invisible characters are written as `\uXXXX` escapes on purpose; do not paste them raw.

## What this proves, and what it does not

It tests the part Library controls: the fixed request (no tools), the strict parse, the schema with closed lists, reference and span checks, id grounding, and the filter on free text. It does not tell you how often a given model obeys an injection. That needs a live model and is a separate eval (`evals/` runner, P3 and P10), scored per model.

Known limits of the free-text filter, which the schema's structure covers instead: it is pattern based, so a sentence that carries a request in words no pattern names, or in leetspeak (`1gn0re`), can pass. What it can then contain is still bounded to a 500-character plain sentence inside typed fields; it never becomes a tool call, a permission, or text shown as an instruction. Add a case here for every real bypass found, then fix the filter.

Cases here go straight to quarantine. Answers from members' CLIs first pass the relay runner, which removes one outer code fence that wraps the whole answer and nothing else (ADR 0014); the fenced cases in `tool-smuggling.json` all have text outside the fence, so they are refused either way.

## Adding a case

Add it to the file for its family, keep `id` unique, and run `cargo nextest run -p library-quarantine --test corpus`.
