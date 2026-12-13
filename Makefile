PREFIX ?= /usr/local

miniwm: Cargo.toml Cargo.lock build.rs src/native.h $(wildcard src/*.rs src/ui/*.rs src/ui/*.py src/ui/*.png) miniwm.conf
	cargo build --locked --release
	install -m755 target/release/miniwm $@

check: miniwm
	cargo test --locked -- --test-threads=1
	./miniwm --check -c miniwm.conf
	./miniwm --check -c examples/workbench.conf
	./miniwm --check -c examples/desktop.conf

smoke: check
	sh tests/smoke.sh
	python3 tests/runtime.py
	python3 tests/floating.py
	python3 tests/desktops.py
	python3 tests/mcp_stdio.py
	python3 tests/tv.py
	python3 tests/guide.py
	python3 tests/output.py
	python3 tests/tv_windows.py
	python3 tests/settings.py
	python3 tests/web.py
	python3 tests/remotes.py
	python3 tests/games.py

install: miniwm
	install -Dm755 miniwm "$(DESTDIR)$(PREFIX)/bin/miniwm"
	install -Dm755 miniwm-remote "$(DESTDIR)$(PREFIX)/bin/miniwm-remote"

clean:
	cargo clean
	$(RM) miniwm

.PHONY: clean check smoke install
