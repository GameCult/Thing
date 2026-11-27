# thing-core goldens

`resolve-*.bin` is a CultCache single-file store holding one resolved surface document under the
pinned clock; `resolve-*.txt` is the `{:#?}` text of the same document. The binary is the oracle and
the text is compared beside it. `THING_BLESS=1` through `thing_testkit::golden::check_with_text` is
the only way either changes.
