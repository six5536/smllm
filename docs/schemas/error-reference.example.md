---
type: ErrorReference
id: error-fmt-99
title: "FMT-99: The machine's colour"
description: The findings that smllm validate reports when a machine's colour isn't one that a picture of the machine can show.
code: FMT-99
---

# FMT-99: The machine's colour

A finding of `FMT-99` means that the machine's `meta.colour` is a colour that a picture of the machine can't show. The [rules page][sokf:reference-validate-rules] says what the rule checks.

## Messages

```text
<file>:<line>: error: meta.colour: unknown colour <colour> (FMT-99)
```

## Cause

The machine sets `meta.colour` to a name that isn't one of the colours that `smllm graph` knows, such as a misspelt name.

## Fix

Set `meta.colour` to one of the colours that the rules page lists, or remove the key to take the default colour.

## Example

This machine sets a colour that doesn't exist:

**`.smllm/fix.smllm.yaml`**

```yaml
id: fix
initial: TRIAGE
meta:
  smllm: 1
  colour: blurple
states:
  TRIAGE:
    on:
      reproduced: DONE
  DONE:
    type: final
```

`smllm validate` reports the colour:

```console
$ smllm validate
.smllm/fix.smllm.yaml:5: error: meta.colour: unknown colour blurple (FMT-99)
1 error, 0 warnings, 0 info
[exit 1]
```

The fixed machine sets a colour that the picture can show:

**`.smllm/fix.smllm.yaml`**

```yaml
id: fix
initial: TRIAGE
meta:
  smllm: 1
  colour: blue
states:
  TRIAGE:
    on:
      reproduced: DONE
  DONE:
    type: final
```

`smllm validate` reports no finding:

```console
$ smllm validate
0 errors, 0 warnings, 0 info
```
