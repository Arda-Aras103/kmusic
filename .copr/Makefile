# Fedora COPR make_srpm entry point for KMusic
# Usage (COPR): make -f .copr/Makefile srpm outdir="<outdir>" spec="<spec>"
# Usage (local): make -f .copr/Makefile srpm outdir=/tmp/kmusic-srpm

SHELL := /usr/bin/env bash
outdir ?= $(CURDIR)
spec ?= packaging/kmusic.spec

.PHONY: srpm

srpm:
	set -euo pipefail; \
	if ! command -v cargo >/dev/null 2>&1; then \
		if [ "$$(id -u)" -eq 0 ]; then \
			dnf -y install cargo; \
		else \
			echo "cargo is required to vendor dependencies" >&2; exit 1; \
		fi; \
	fi; \
	if ! command -v rpmbuild >/dev/null 2>&1; then \
		if [ "$$(id -u)" -eq 0 ]; then \
			dnf -y install rpm-build; \
		else \
			echo "rpmbuild is required" >&2; exit 1; \
		fi; \
	fi; \
	VERSION="$$(grep -m1 '^version = ' Cargo.toml | cut -d'"' -f2)"; \
	WORKDIR="$$(mktemp -d)"; \
	trap 'rm -rf "$$WORKDIR"' EXIT; \
	mkdir -p "$$WORKDIR/SOURCES" "$$WORKDIR/SPECS" "$$WORKDIR/vendor-stage/.cargo" "$(outdir)"; \
	if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then \
		git archive --format=tar.gz --prefix="kmusic-$${VERSION}/" HEAD \
			-o "$$WORKDIR/SOURCES/kmusic-$${VERSION}.tar.gz"; \
	else \
		tar --exclude='./target' --exclude='./.git' \
			--transform="s,^\.,kmusic-$${VERSION}," \
			-czf "$$WORKDIR/SOURCES/kmusic-$${VERSION}.tar.gz" .; \
	fi; \
	cargo vendor --locked "$$WORKDIR/vendor-stage/vendor" > "$$WORKDIR/vendor-stage/.cargo/config.toml"; \
	sed -i "s|$$WORKDIR/vendor-stage/vendor|vendor|g" "$$WORKDIR/vendor-stage/.cargo/config.toml"; \
	tar -C "$$WORKDIR/vendor-stage" -cJf "$$WORKDIR/SOURCES/kmusic-$${VERSION}-vendor.tar.xz" vendor .cargo; \
	sed "s/^Version:.*/Version:        $${VERSION}/" "$(spec)" > "$$WORKDIR/SPECS/kmusic.spec"; \
	rpmbuild -bs \
		--define "_topdir $$WORKDIR" \
		--define "_sourcedir $$WORKDIR/SOURCES" \
		--define "_srcrpmdir $(outdir)" \
		"$$WORKDIR/SPECS/kmusic.spec"
