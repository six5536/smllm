---
type: Explanation
id: explanation-why-events-have-descriptions
title: Why each event has a description
description: Why smllm asks for a description of each event that a machine declares, and what the agent does with it.
order: "90"
---

# Why each event has a description

An agent picks an event by its name alone, and a name such as `done` can mean several things. smllm shows the agent each event of its state with the event's description, so that the agent fires the event whose meaning fits the work that it has done.

- [A name isn't enough](#a-name-isnt-enough)
- [Where the agent sees the description](#where-the-agent-sees-the-description)

## A name isn't enough

A machine names its events in a few words, because the names appear in pictures and in the audit of a session. A name such as `fixed` doesn't say whether the agent fires it after the code changes or after the tests pass. The description says when to fire the event, in a sentence that the agent reads at the moment that it chooses.

## Where the agent sees the description

smllm lists each event of the current state with its description in the `<events>` block of every state's text, and again when the agent tries to stop before it has fired one. The agent reads the description at each choice, so a machine that describes its events needs no list of them in its prompts.

## See also

- [The text that the agent sees][sokf:reference-agent-text]
- [The rules of smllm validate][sokf:reference-validate-rules]
