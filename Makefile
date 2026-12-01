COMMAND := $(shell sed -n '1,/^\[/s/^command *= *"\(.*\)"/\1/p' config.toml)
NAME := $(shell sed -n '1,/^\[/s/^name *= *"\(.*\)"/\1/p' config.toml)

ifeq ($(shell uname),Darwin)
DATA := $(HOME)/Library/Application Support/$(NAME)
else
DATA := $(or $(XDG_CONFIG_HOME),$(HOME)/.config)/$(COMMAND)
endif

BIN := $(HOME)/.local/bin
MAIN := $(shell [ "$$(git rev-parse --git-dir)" = "$$(git rev-parse --git-common-dir)" ] && echo 1)

.PHONY: run compile stop clean check
run:
	$(if $(MAIN),mkdir -p "$(BIN)" && ln -sfn "$(CURDIR)/target/agents/$(COMMAND)/debug/$(COMMAND)" "$(BIN)/$(COMMAND)")
	CARGO_TARGET_DIR="$(CURDIR)/target/agents/$(COMMAND)" cargo run -p cli --bin $(COMMAND)

compile:
	CARGO_TARGET_DIR="$(CURDIR)/target/agents/compile" cargo build --release -p cli --bin $(COMMAND)
	mkdir -p dist && install -m 755 "target/agents/compile/release/$(COMMAND)" "dist/$(COMMAND)"

stop:
	@test -n "$(NAME)" -a -n "$(COMMAND)" -a -n "$(DATA)"
	@who=$$(id -u); left() { pgrep -u $$who -x "$(COMMAND)"; pgrep -u $$who -f "^$(DATA)/plugins/"; }; \
	ask() { pkill -$$1 -u $$who -x "$(COMMAND)"; [ "$$2" = all ] && pkill -$$1 -u $$who -f "^$(DATA)/plugins/"; true; }; \
	wait_for() { n=0; while [ -n "$$(left)" ] && [ $$n -lt $$1 ]; do sleep 0.2; n=$$((n+1)); done; }; \
	if [ -z "$$(left)" ]; then echo "nenhum $(COMMAND) rodando"; exit 0; fi; \
	ask INT; wait_for 50; ask TERM all; wait_for 25; ask KILL all; wait_for 10; \
	if [ -n "$$(left)" ]; then echo "não parou: $$(left | tr '\n' ' ')"; exit 1; fi; echo "$(COMMAND) parado"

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
