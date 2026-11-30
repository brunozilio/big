COMMAND := $(shell sed -n '1,/^\[/s/^command *= *"\(.*\)"/\1/p' config.toml)
NAME := $(shell sed -n '1,/^\[/s/^name *= *"\(.*\)"/\1/p' config.toml)

ifeq ($(shell uname),Darwin)
DATA := $(HOME)/Library/Application Support/$(NAME)
else
DATA := $(or $(XDG_CONFIG_HOME),$(HOME)/.config)/$(COMMAND)
endif

BIN := $(HOME)/.local/bin
MAIN := $(shell [ "$$(git rev-parse --git-dir)" = "$$(git rev-parse --git-common-dir)" ] && echo 1)

.PHONY: run clean check
run:
	$(if $(MAIN),mkdir -p "$(BIN)" && ln -sfn "$(CURDIR)/target/agents/$(COMMAND)/debug/$(COMMAND)" "$(BIN)/$(COMMAND)")
	CARGO_TARGET_DIR="$(CURDIR)/target/agents/$(COMMAND)" cargo run -p cli --bin $(COMMAND)

clean:
	@if pgrep -x "$(COMMAND)" >/dev/null; then echo "$(COMMAND) está rodando; pare antes de limpar"; exit 1; fi
	@test -n "$(NAME)" -a -n "$(COMMAND)"
	rm -rf "$(DATA)"

check: export CARGO_TARGET_DIR = $(CURDIR)/target/agents/check
check:
	cargo nextest run --workspace
	cargo clippy --workspace --all-targets -- -D warnings
	cargo run -p xtask -- lint
	cd web && bun run typecheck && bun test
	web/node_modules/.bin/tsc --noEmit -p .
	bun test content --pass-with-no-tests
