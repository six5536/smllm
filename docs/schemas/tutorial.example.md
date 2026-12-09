---
type: Tutorial
id: tutorial-review-machine
title: A machine for a code review
description: Write a state machine that takes an agent through a code review, from reading the change to its verdict, and check it.
order: "40"
---

# A machine for a code review

In this tutorial you write a state machine that takes an agent through a code review, from reading the change to writing its verdict, and you check the machine. At the end you can give any review a fixed order of steps.

## Before you begin

- smllm is installed, as the [README](https://github.com/six5536/smllm#install) shows.
- You have a project folder that is a git repository, with a config that `smllm init` wrote.

## Step 1: scaffold the machine

`smllm new` writes a template machine and lists it in the config, so that smllm finds it:

```console
$ smllm new review --write
created .smllm/review.smllm.yaml and listed it in .smllm/config.toml
```

## Step 2: write the states

Replace the template with this machine. In `READ` the agent reads the change, in `VERDICT` it writes its verdict, and `DONE` ends the review.

**`.smllm/review.smllm.yaml`**

```yaml
id: review
description: Review a change, from reading it to the verdict.
initial: READ
meta:
  smllm: 1
  events:
    read:
      description: Fire after you have read every file of the change.
    judged:
      description: Fire after you have written the verdict.
states:
  READ:
    meta: { entryPoint: true }
    entry: { type: prompt, params: { text: "Read every file of the change, then fire read." } }
    on:
      read: VERDICT
  VERDICT:
    entry: { type: prompt, params: { text: "Write your verdict on the change, then fire judged." } }
    on:
      judged: DONE
  DONE:
    type: final
```

## Step 3: check the machine

`smllm validate` checks every machine of the config before an agent runs it:

```console
$ smllm validate
0 errors, 0 warnings, 0 info
```

- The run reports no finding, so each target state exists, and each state can be reached.

## What's next

- [Connect an agent][sokf:tutorial-connect-an-agent]
- [The rules of smllm validate][sokf:reference-validate-rules]
