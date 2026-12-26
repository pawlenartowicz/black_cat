# Installs into the user's home by default; no root needed. Packagers set
# PREFIX=/usr and DESTDIR to stage into a package root.
PREFIX ?= $(HOME)/.local
DESTDIR ?=
BINS := target/release/black_cat target/release/black_cat-settings
APP_ID := io.github.pawlenartowicz.BlackCat
ROOT := $(DESTDIR)$(PREFIX)
# Keeps the home directory (sources, toolchain, crate cache) out of the binary.
export RUSTFLAGS := --remap-path-prefix=$(HOME)=~

.PHONY: build test install uninstall packages

build:
	cargo build --release

test:
	cargo test

install: build
	install -Dm755 -t $(ROOT)/bin $(BINS)
	install -Dm644 data/$(APP_ID).desktop $(ROOT)/share/applications/$(APP_ID).desktop
	install -Dm644 data/$(APP_ID).png $(ROOT)/share/icons/hicolor/16x16/apps/$(APP_ID).png

uninstall:
	rm -f $(ROOT)/bin/black_cat $(ROOT)/bin/black_cat-settings $(ROOT)/share/applications/$(APP_ID).desktop
	rm -f $(ROOT)/share/icons/hicolor/16x16/apps/$(APP_ID).png

# Needs nfpm (https://nfpm.goreleaser.com) and VERSION, as in `make packages VERSION=0.1.0`.
packages: build
	VERSION=$(VERSION) nfpm package -f packaging/nfpm.yaml -p deb -t black-cat.deb
	VERSION=$(VERSION) nfpm package -f packaging/nfpm.yaml -p rpm -t black-cat.rpm
