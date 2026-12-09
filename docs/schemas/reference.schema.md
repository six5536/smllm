---
type: Schema
id: schema-reference
title: Reference schema
description: A page where a reader looks up facts, such as the forms of the status line row or the rules of smllm validate.
---

````yaml
line-limit: 800

root: /docs/reference

frontmatter:
  type:
    const: Reference
  id:
    template: "reference-${:slug}"
  title: {}
  description: {}
  order:
    pattern: "^[1-9][0-9]*$"
  generator:
    optional: true
    enum: [info-rules, info-schema, man-markdown]

sections:
  - heading: { from: title }
    level: 1
    subheadings-open: true
    blocks-ordered: false
    blocks:
      - kind: prose
        repeat: true
      - kind: table
        optional: true
        columns: [Code, Rule, What validate checks]
      - kind: code
        optional: true
        repeat: true
        lang: any
      - kind: bullet-list
        optional: true
        repeat: true
````

A reference page lists facts for a reader to look up. It is complete, follows a fixed order, and tells no story. The findings of `smllm validate` have their own type of page, the error reference.

A generated page gives its generator in `generator`, the command that writes the body of the page. Make a change to a generated page in the input of its generator, not in the page, because the generator rewrites the page. The `description` says, in one sentence, what the reader looks up on the page, and `order` places the page in the reference, smallest first.

# ${title}

Say what the page lists, and the order of the list. A code block shows a form or an output as smllm prints it, and a list gives facts that have one dimension, such as the meaning of each part of a form. The table of the rules page lists each rule with its code, its name, and what it checks. Put any other table under a subheading, which the schema allows to contain any blocks.
