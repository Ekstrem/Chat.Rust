# Board traceability: pinned .NET → discovery → будущий Rust acceptance

Baseline: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`.
Все Rust IDs ниже — **предлагаемые**, текущий статус каждого теста **Missing**.
Полный Type.Method inventory и oracles: [test-case-parity.md](test-case-parity.md).

## 1. Сквозная трассировка требований

| ID | Фактическое поведение | .NET evidence | Discovery | Исходный / будущий oracle |
|---|---|---|---|---|
| B-01 | Read-only, no aggregate, no commands | `QueryController.cs`; отсутствие command/event types; `BoardPublisher.cs` | 01 §4; 02 §0/§6; 03 | P04; запрет 2xx на write |
| B-02 | JWT issuer/audience/signature/lifetime, no bypass | `Program.cs:11-16,33-47` | 04 §2 | P01/P03/P12; JWT gaps G-02 |
| B-03 | Exact product claim + configured product + role; no auto-onboard | `QueryController.cs:60-66`; `BoardOptions.cs` | 01 §8; 04 §2 | P01; product isolation |
| B-04 | Cards list/status/limit/cursor | `QueryController.Cards`; `BoardReadService.ListAsync` | 04 Q1, §5–§8 | P05/P08; G-01 |
| B-05 | Personal queue только `NextRole=role` | `QueryController.MyActions`; `BoardReadService.cs:41-45` | 04 Q2 | P01/P05/P09 |
| B-06 | Card detail и unknown 404 | `QueryController.Card`; `BoardReadService.CardAsync` | 04 Q3 | P01; unknown-card gap G-01 |
| B-07 | Восемь statuses и parser rules | `BoardCardParser.cs`; `BoardReadService.cs:12-15` | 01 §7; 05 §7 | P09/P10/P11; P02/P05 |
| B-08 | Unbuilt/empty/fresh/stale | `BoardReadService.SnapshotAsync`; `BoardPublisher.MarkFailureAsync` | 02 §1/§8; 04 §3/§7 | P01/P02/P03/P12 |
| B-09 | Keyset cursor + HMAC + generation conflict | `BoardCursorCodec.cs`; `CursorPayload.cs`; `BoardReadService.cs:46-60` | 04 §6 | P08 + G-03 |
| B-10 | `/hc`, отсутствие `/metrics` | `Program.cs:49-59`; полный route grep | 01 §5; 04 §1/§9 | G-04, Missing |
| B-11 | Read-only safe Git adapter | `IGitSnapshotReader.cs`; `GitSnapshotReader.cs` | 02 §3 | P07; Git negatives G-05 |
| B-12 | Explicit manifest, strict parser, duplicate rejection | `BoardPublisher.cs:44-57`; `BoardCardParser.cs` | 02 §4; 05 §5/§7 | P04/P07/P09–P11 |
| B-13 | Full snapshot, atomic pointer, unchanged no-op | `BoardPublisher.cs:59-126`; `BoardReadService` transactions | 02 §1/§7; 05 §8 | P01/P02/P10/P12 |
| B-14 | RulesVersion + RulesEpoch/fences/rollback | `BoardRulesVersion.cs`; `BoardPublisher.cs:70-98`; `BoardEpochTests.cs` | 05 §6 | P02/P12 + G-06 |
| B-15 | Concurrency и stale suppression | `BoardPublisher.cs:33-43,79-87,128-167`; `BlockingGitReader.cs` | 02 §7 | P10/P02 |
| B-16 | Три PostgreSQL tables, keys/indexes/migrate | `BoardDbContext.cs`; `InitialBoardReadStore.cs` | 05 §1–§4 | P01/P02/P06/P07/P12 + migration gap G-07 |
| B-17 | 12 methods / 15 cases; isolated LiveSmoke | `Board.IntegrationTests` четыре test classes | parity все P01–P12 | .NET 15/15 direct PASS по lead; Rust Missing |

## 2. Route → application → Read Store → DTO

| Route | Controller | Handler | Reads | DTO | Test parity |
|---|---|---|---|---|---|
| GET `/api/boards/{product}/cards` | `QueryController.Cards` | `ListAsync(..., myActions=false)` | sync + generation + filtered cards | `BoardListDto` | P01/P05/P08/P12 |
| GET `/api/boards/{product}/my-actions` | `QueryController.MyActions` | `ListAsync(..., myActions=true)` | sync + generation + `NextRole=role` cards | `BoardListDto` | P01/P02/P05/P12 |
| GET `/api/boards/{product}/cards/{cardId}` | `QueryController.Card` | `CardAsync` | sync + generation + one card | `BoardItemDto` / 404 | P01 |
| GET `/hc` | `MapHealthChecks` | ASP.NET Core health pipeline | Зарегистрированных probes нет | Стандартный health body | G-04 |
| `/metrics` | — | — | — | **Нет route** | G-04: подтвердить отсутствие до отдельного решения |

## 3. Git/config → projection

| Stage | Вход | Output / guard | Evidence |
|---|---|---|---|
| Poll | `BoardOptions.Projects` | Sorted sequential per-product `PublishAsync`; immediate first pass | `BoardPoller.cs` |
| HEAD | Trusted RepositoryPath + Branch | Full lowercase 40/64 SHA | `GitSnapshotReader.ReadHeadAsync` |
| Manifest | Unique validated CardPaths | Ровно один regular blob per path, strict UTF-8 | `ReadCardTextAsync` |
| Parse | Markdown + CoordinatorRole + KnownRoles | `BoardSourceCard`, либо exception | `BoardCardParser.Parse` |
| Version | Canonical config | Lowercase SHA-256 rulesVersion; separate epoch | `BoardRulesVersion.cs` |
| Build | HEAD + all cards + observed pointer | Полный candidate, duplicate ID guard | `BoardPublisher.PublishAsync` |
| Commit | Locks + second HEAD + fences | New generation/cards/pointer или no-op | `BoardPublisher.cs:59-126` |
| Failure | Exception + observed pointer/epoch | `error` только если worker не superseded/fenced | `MarkFailureAsync` |
| Query | Active pointer | Consistent snapshot DTO; freshness on read | `BoardReadService.cs` |

Цепочка `Request → Command → Aggregate → Event → MV` отсутствует намеренно.

## 4. DTO ↔ storage

| DTO group | Source columns | Документ |
|---|---|---|
| `snapshot` | generation: Generation/CommitSha/RulesVersion/PublishedAt; sync: LastCheckedAt; calculated Freshness | 04 §4; 05 §2–§3 |
| `item` / `items[]` | card: CardId/Title/Status/SourcePath/NextAction/NextRole/BlockReason/UnblockCondition/Diagnostic | 04 §4; 05 §4 |
| `total` | COUNT active product/generation + status/nextRole filter до cursor | 04 §4/§6 |
| `nextCursor` | HMAC payload Generation/Product/Subject/Filter/CardId | 04 §6 |

`Product` и `Generation` присутствуют внутри snapshot/card keys, но не дублируются в каждом
`BoardCardDto`. `RulesEpoch` и sync internals не expose.

## 5. Evidence boundary

- Discovery выполнен чтением pinned .NET source; код и другие docs не изменялись.
- Запусков dev/prod, Board service, build или tests этим subagent не было.
- Переданные lead 15/15 direct PASS и parser/cursor golden относятся к исходному baseline;
  они не создают Rust implementation и не превращают Missing в PASS.
- Draft drift и uncovered cases не замаскированы существующими названиями тестов.
