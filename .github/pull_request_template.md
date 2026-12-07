## Spec

<!-- Ссылка на issue/канвас и проверяемые требования. -->

## Design

<!-- Затронутые traits/crates, wire/DB compatibility, отклонённые альтернативы. -->

## Implementation

- [ ] Domain не зависит от HTTP/DB
- [ ] Изменения VO имеют стабильные aliases
- [ ] Инварианты и state transitions покрыты тестами
- [ ] Incremental == Rebuild (если меняется проекция)

## Verification

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo build --workspace --all-targets --locked`
- [ ] `cargo test --workspace --locked`
- [ ] Docker/миграции проверены, если затронуты

## Review

<!-- Несовместимости, санкционированные обходы и оставшиеся ограничения. -->
