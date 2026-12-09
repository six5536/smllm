---
type: Schema
id: schema-how-to
title: How-to guide schema
description: One task with smllm, shown from start to finish, for a reader who knows what they want to do.
---

````yaml
line-limit: 400

root: /docs/how-to

frontmatter:
  type:
    const: HowTo
  id:
    template: "how-to-${:slug}"
  title:
    pattern: "^[A-Z][a-z]+ [^.]+$"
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
    optional: true
    blocks:
      - kind: bullet-list
  - heading: Steps
    level: 2
    blocks-ordered: false
    blocks:
      - kind: numbered-list
        repeat: true
        each:
          blocks:
            - kind: group
              optional: true
              repeat: true
              blocks:
                - kind: code
                  lang: any
                - kind: prose
                  optional: true
                  repeat: true
      - kind: prose
        optional: true
        repeat: true
      - kind: code
        optional: true
        repeat: true
        lang: [console]
      - kind: code
        optional: true
        repeat: true
        lang: any
  - heading: Troubleshooting
    level: 2
    optional: true
    blocks:
      - kind: bullet-list
  - heading: See also
    level: 2
    blocks:
      - kind: bullet-list
        each:
          template: "[${}][sokf:${:ref}]"
````

A how-to guide shows one task from start to finish, such as showing smllm in the status line, for a reader who already knows what they want to do. State only the rules that the task needs, and link to the reference and the explanations for the rest, because the reader wants the task done.

The example test runs every example. It writes each file that follows a caption, a line that contains only the file's name in bold code. It runs each command of a `console` block, checks each block of agent text, and compares the output with the page. A run that exits with a code other than 0 ends with `[exit N]`. A shell snippet that the reader adapts, such as a line of a status line script, isn't run.

The title gives the task, starting with a verb, in the words that a reader would search for. The `description` says, in one sentence, what the reader achieves, and `order` places the guide among the how-to guides, smallest first.

# ${title}

Say when the reader needs to do this task, and what they have when they finish.

## Before you begin

List what the reader needs before the first step, each with a link to the page that explains it. Leave the section out if the reader needs nothing beyond smllm.

## Steps

Give each action a separate item in a numbered list. Put a file or a run that belongs to a step after the item, or inside it, indented to the item's text, and follow each code block with the prose that explains it, where it needs any. Between the steps, a paragraph is either a caption, with a file's name in bold code, or a sentence that says what a run shows.

## Troubleshooting

List the problems that the reader might meet during the task, each with its fix.

## See also

Link to the reference pages and the explanations that relate to the task, one in each item.
