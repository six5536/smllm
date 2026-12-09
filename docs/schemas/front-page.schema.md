---
type: Schema
id: schema-front-page
title: Front page schema
description: The page that the site opens on, which says who each section is for and where each reader starts.
---

````yaml
line-limit: 100

frontmatter:
  type:
    const: FrontPage
  id:
    const: welcome
  title: {}
  description: {}

sections:
  - heading: { from: title }
    level: 1
    blocks:
      - kind: prose
        max: { hard: 2, when-at-limit: "Give each kind of reader its start in the section Where to start." }
  - heading: Where to start
    level: 2
    blocks:
      - kind: bullet-list
        each:
          template: "**${}**: ${}[${}][sokf:${:ref}]${}"
  - heading: The sections
    level: 2
    blocks:
      - kind: bullet-list
        each:
          template: "**${}**: ${}"
````

The front page is the first page of the site. It says what smllm is in a sentence or two, then gives each kind of reader the page to start from, then lists the sections of the documentation. It contains no rule and no example, because each of those has its own page.

The `description` says, in one sentence, what the documentation covers.

# ${title}

Say what smllm is, and what the documentation helps the reader do.

## Where to start

Name one kind of reader in bold in each item, then link the page where that reader starts.

## The sections

Name one section of the documentation in bold in each item, and say what a reader finds there.
