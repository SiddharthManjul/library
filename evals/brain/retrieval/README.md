# Retrieval eval

A small corpus of facts, entities and summaries, and questions with the records that answer them. The score is recall@10: for each question, the share of its relevant records in the top 10, averaged. The P4 gate is 0.90. It runs as a test (`cargo nextest run -p library-node --test retrieval`) against the in-memory full-text index; local embeddings (P4-07) and the reranker (P4-08) will be scored on the same set when they land.

The questions share words with their answers. Paraphrases with no shared words ("why are buyers in Germany waiting?") need embeddings; add them here when those land, and expect full-text alone to miss them.
