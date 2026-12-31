# thing-contract-parity

The names the C# package `GameCult.Thing.Contract` gives its types. The C# package owns them because CultLib's C# reference compares catalog type names when a store reopens, and every runtime package is held to the C# names. `ParamName` is in the set as `SlotNode.Param`'s type; the Param arms fold it into their own classes.

| File | Rows |
|---|---|
| `catalog-members.tsv` | One row per document slot, `schemaId`, `slot`, `memberName`, `typeName`, as `Wire.Registry`'s catalog entries print them. A list slot reads `System.Collections.Immutable.ImmutableArray<GameCult.Thing.Contract.X>`. |
| `type-names.txt` | The full name of every public type in `GameCult.Thing.Contract`, sorted ordinally. |
| `written-by-cs.cc` | Historical v1 single-file store the C# package wrote. Preserved read-only for v1 refusal checks. |
| `written-by-rs.cc` | Historical v1 single-file store `thing-contract` wrote. Preserved read-only for v1 refusal checks. |
| `written-by-ts.cc` | Historical v1 single-file store `@gamecult/thing-contract` wrote. Preserved read-only for v1 refusal checks. |
| `written-by-cs-v2.cc` | Historical v2 single-file store the C# package wrote. Preserved read-only for v2 refusal checks. |
| `written-by-rs-v2.cc` | Historical v2 single-file store `thing-contract` wrote. Preserved read-only for v2 refusal checks. |
| `written-by-ts-v2.cc` | Historical v2 single-file store `@gamecult/thing-contract` wrote. Preserved read-only for v2 refusal checks. |
| `written-by-cs-v3.cc` | Single-file v3 store the C# package's CultCache wrote from its own builders, one record of each kind. `packages/thing-contract/test/parity.test.ts` and `crates/thing-contract/tests/foreign_stores.rs` read it. Regenerate: `THING_PARITY_WRITE=1 dotnet test tests/GameCult.Thing.Contract.Tests` (`ParityTests.cs`). |
| `written-by-rs-v3.cc` | The same five v3 records, written by `thing-contract`'s cultcache-rs under a pinned clock. `ParityTests.cs`, `parity.test.ts`, and `store.test.ts` read it. Regenerate: `THING_BLESS=1 cargo test -p thing-contract` (`crates/thing-contract/tests/goldens.rs`). |
| `written-by-ts-v3.cc` | The same five v3 records, written by `@gamecult/thing-contract`'s CultCache. `ParityTests.cs` and `foreign_stores.rs` read it. Regenerate: `THING_PARITY_WRITE=1 npm test` in `packages/thing-contract` (`parity.test.ts`). |

`tests/GameCult.Thing.Contract.Tests/NameSetTests.cs` fails when either file disagrees with the C# types. The two name files change only in the commit that changes the C# types, and the other runtime packages read them without writing them. Each `.cc` is written by its own package and read by the other two.
