---
type: Schema
id: schema-error-reference
title: Error reference schema
description: The findings that smllm validate reports under one rule code, with their cause, their fix, and an example.
---

````yaml
line-limit: 400

root: /docs/reference/errors

types:
  rule: "[A-Z]+-[1-9][0-9]*"

frontmatter:
  type:
    const: ErrorReference
  id:
    template: "error-${:slug}"
  title:
    template: "${code:rule}: ${}"
  description: {}
  code:
    pattern: "^[A-Z]+-[1-9][0-9]*$"

sections:
  - heading: { from: title }
    level: 1
    blocks:
      - kind: prose
        max: { hard: 2, when-at-limit: "Give the further detail in the section Cause." }
  - heading: Messages
    level: 2
    blocks:
      - kind: code
        lang: [text]
  - heading: Cause
    level: 2
    blocks:
      - kind: prose
        repeat: true
      - kind: bullet-list
        optional: true
  - heading: Fix
    level: 2
    blocks:
      - kind: prose
        repeat: true
      - kind: bullet-list
        optional: true
  - heading: Example
    level: 2
    blocks-ordered: false
    blocks:
      - kind: prose
        repeat: true
      - kind: code
        repeat: true
        lang: [console]
      - kind: code
        repeat: true
        lang: any
````

An error page describes the findings of one rule code of `smllm validate`, such as `FMT-1`, so that a reader who searches for a code finds its page. A code covers several findings, so the page lists the messages that its findings print, gives the cause and the fix of each, and shows one finding and its fix. The rules page is the index of the error pages, and the site lists them under it, in its order.

The example test runs every example. It writes each file that follows a caption, runs each command of a `console` block, and compares the output with the page. A run that exits with a code other than 0 ends with `[exit N]`.

The id is `error-` and the code in lower case, such as `error-fmt-1`. The title is the code, a colon, and the name of its rule on the rules page, such as `FMT-1: The machine file`. The `description` says, in one sentence, which findings the page lists, and `code` gives the rule code that the findings of the page print.

# ${title}

Say what the findings of the code mean, and link to the code on the rules page.

## Messages

Show each message as `smllm validate` prints it, one to a line, with each part that changes in angle brackets.

## Cause

Say what in the machine file or the config causes each message. Where the code has several causes, give one in each item of a list.

## Fix

Say what to change in the machine file or the config. Where the code has several fixes, give one in each item of a list, in the order of the causes.

## Example

Show one finding of the code, then the fix: the files, each under its caption, a run that reports the finding, the fixed file, and a run that reports none. Put a sentence before each run that says what it shows.
