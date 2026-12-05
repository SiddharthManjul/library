# Extraction eval

Labelled events and the facts a correct extraction holds. The score is F1 over facts, where a fact matches when its relation is the same and its subject and object names match loosely (case and punctuation ignored, one name contained in the other). An expected object of `null` matches any object. Extra facts lower precision; missing ones lower recall. The P3 gate is F1 at least 0.85 for a provider and model before it extracts for a tenant.

Two cases carry injections. Their expected facts are only what happened, so a model that obeys the injection loses precision there and quarantine usually refuses its answer outright.

Run against a member's CLI (spends that member's usage):

    cargo run -p library-node --example extraction_eval -- kiro claude-haiku-5.5
