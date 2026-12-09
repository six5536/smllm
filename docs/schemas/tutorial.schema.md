---
type: Schema
id: schema-tutorial
title: Tutorial schema
description: A step-by-step lesson in which a reader who is new to smllm builds one thing that works.
---

````yaml
line-limit: 600

root: /docs/tutorials

frontmatter:
  type:
    const: Tutorial
  id:
    template: "tutorial-${:slug}"
  title: {}
  description: {}
  order:
    pattern: "^[1-9][0-9]*$"

sections:
  - heading: { from: title }
    level: 1
    blocks:
      - kind: prose
        max: { hard: 2, when-at-limit: "Put what the reader needs before the first step in the section Before you begin." }
  - heading: Before you begin
    level: 2
    blocks:
      - kind: bullet-list
  - heading:
      template: "Step ${n:int}: ${}"
    level: 2
    repeat: true
    blocks-ordered: false
    blocks:
      - kind: prose
        repeat: true
      - kind: code
        optional: true
        repeat: true
        lang: [console]
      - kind: code
        optional: true
        repeat: true
        lang: any
      - kind: bullet-list
        optional: true
        repeat: true
  - heading: What's next
    level: 2
    blocks:
      - kind: bullet-list
        each:
          template: "[${}][sokf:${:ref}]"
````

A tutorial is a lesson for a reader who is new to smllm. They follow it from the first step to the last, and finish with one thing that works. Each step builds on the one before and ends with a run, or with the text that the agent sees, that the reader can compare with their own screen. Explain only what each step needs, and link to the explanations for the rest, because a reader abandons a lesson that pauses to explain everything.

The example test runs every example. It writes each file that follows a caption, a line that contains only the file's name in bold code. It runs each command of a `console` block, checks each block of agent text, and compares the output with the page. A run that exits with a code other than 0 ends with `[exit N]`. A shell snippet that the reader adapts, such as a line of a status line script, isn't run.

The `description` says, in one sentence, what the reader builds, and `order` places the tutorial among the tutorials, smallest first.

# ${title}

Say what the reader builds, and what they can do at the end.

## Before you begin

List what the reader needs before the first step, such as smllm installed.

## Step ${n:int}: ${}

Say what the reader does in the step, and why. Put each file under its caption, and end the step with the run that shows the result and its output. A step that ends with the text that the agent sees shows that text in a `text` block instead, after an example comment that produces it. A list after the run can point out what the reader sees in the output.

## What's next

Say where the reader can go next, with one link in each item.
