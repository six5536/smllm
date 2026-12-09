---
type: Reference
id: reference-instance-refs
title: Instance refs
description: The forms of the ref that identifies an instance, and where smllm prints it.
order: "90"
---

# Instance refs

This page lists the parts of the ref that identifies an instance, then the places where smllm prints it.

A ref has the instance's kind and its id, joined by a space:

```text
issue GH-123
```

- `issue` is the kind that the machine's `meta.instance.kind` declares.
- `GH-123` is the value of the param that sets the ref, which the pattern of `meta.instance.ref` checks.

smllm prints the ref in the header of each state's text, in the status line row, and in `smllm instance list`.
