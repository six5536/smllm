---
type: Schema
id: schema-explanation
title: Explanation schema
description: Why smllm works the way it does, for a reader who wants to understand one part of smllm.
---

````yaml
line-limit: 400

root: /docs/explanation

frontmatter:
  type:
    const: Explanation
  id:
    template: "explanation-${:slug}"
  title: {}
  description: {}
  order:
    pattern: "^[1-9][0-9]*$"

sections:
  - heading: { from: title }
    level: 1
    subheadings-open: true
    blocks:
      - kind: prose
      - kind: bullet-list
        optional: true
        each:
          template: "[${}](#${:slug})"
  - heading: See also
    level: 2
    blocks:
      - kind: bullet-list
        each:
          template: "[${}][sokf:${:ref}]"
````

An explanation describes why smllm works the way it does: the idea behind one part, the choices in its design, and their consequences for the reader. Link to the how-to guides for steps. Where an explanation discusses a rule of `smllm validate`, link to the rule's code on the rules page instead of restating the rule, because the rules page is the public statement of each rule.

The `description` says, in one sentence, what the explanation clarifies, and `order` places the explanation among the explanations, smallest first.

# ${title}

State the question that the explanation answers, and give a short answer. Then give a contents list, with one item for each level-2 section, in order, each linked to its section's heading. Then write the explanation's sections, at level 2.

## See also

Link to the pages that apply or list what the explanation describes, one in each item.
