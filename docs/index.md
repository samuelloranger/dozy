---
layout: home

hero:
  name: dozy
  text: Container updates, watched with one eye open
  tagline: Dozy watches Docker Compose services, finds new images, gathers release notes, and checks whether an update stayed healthy — applying safe updates on a schedule, waiting for your approval, or leaving the image untouched.
  image:
    src: /icon.svg
    alt: dozy
  actions:
    - theme: brand
      text: Get started
      link: /getting-started
    - theme: alt
      text: Configuration
      link: /configuration

features:
  - title: Lanes, not blind auto-update
    details: Choose automatic, approval-required, or excluded lanes per service. Major versions, breaking-change assessments, immature images, and missing backups can hold an update for review.
  - title: Proof it stayed healthy
    details: A post-update verification window records a healthy / degraded / failed verdict with evidence, then checkpoints watch to 23 hours by default. Degraded or failed recommends a one-click rollback from Home; automatic rollback is opt-in per service.
  - title: Works without AI
    details: Release notes get a deterministic, explained risk score — no notes means unknown, never low. An optional summarizer can only raise it, never authorize an update.
---
