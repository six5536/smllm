---
type: HowTo
id: how-to-share-a-machine-between-projects
title: Share a machine between two projects
description: List one machine file in the configs of two projects, so that both use each fix to the machine.
order: "90"
---

# Share a machine between two projects

When two projects follow the same workflow, keep its machine in one file and list the file in both configs. Both projects then use each fix to the machine.

## Before you begin

- Two projects, each with a config that `smllm init` wrote, as in [Your first state machine][sokf:tutorial-first-machine].

## Steps

1. Move the machine file to a folder that both projects can read, such as `~/machines/`:

   ```sh
   mv .smllm/review.smllm.yaml ~/machines/review.smllm.yaml
   ```

2. List the file in the config of each project, by a path relative to the config's folder or by an absolute path:

   ```toml
   [machines]
   files = ["/home/me/machines/review.smllm.yaml"]
   ```

   smllm reads the file wherever it is, and keeps the instances in the state folder of each project.

Check each project's config:

```console
$ smllm validate
0 errors, 0 warnings, 0 info
```

## Troubleshooting

- `smllm validate` reports `FMT-6` for the file: the path doesn't lead to a file that smllm can read. Check the path from the config's folder.

## See also

- [The machine file][sokf:reference-machine-file]
- [Use your machines in every project][sokf:how-to-use-your-machines-in-every-project]
