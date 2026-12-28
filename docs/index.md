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
    details: Updates are watched through configurable checkpoints — 23 hours by default — and recorded with a verdict backed by health checks or HTTP probes. The previous image stays around for rollback.
  - title: Works without AI
    details: An optional summarizer can assess release-note risk, but it can only hold an update back, never authorize one. Without it, Dozy still observes, records changes, and reports failures.
---
