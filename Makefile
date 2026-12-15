# Ruya (Rust). Builds Windows binaries from WSL with cargo-xwin and runs them through WSL interop.
SHELL := /bin/bash
export CARGO_TARGET_DIR ?= $(HOME)/.cache/rsruya-target
export XWIN_ACCEPT_LICENSE := 1
ARCH ?= x64
TARGET := $(if $(filter arm64,$(ARCH)),aarch64-pc-windows-msvc,x86_64-pc-windows-msvc)
LINUX := x86_64-unknown-linux-gnu
ENV := . $(HOME)/.cargo/env &&
CARGO := $(ENV) cargo xwin
BIN := $(CARGO_TARGET_DIR)/$(TARGET)/debug
# Crates that build and test on Linux (no Windows, no UI toolkit).
PORTABLE := -p ruya-core -p ruya-session
WINDOWS := -p ruya-win -p ruya-app -p ruya-cli
GPUI_D3D11 := gpui_renderer_d3d11-0.3.0
SHADERS := shaders/$(GPUI_D3D11)
CSHARP ?= ../guckloch
FIXTURES := crates/ruya-core/tests/fixtures/settings

.PHONY: help build release run test test-linux test-win test-desktop check clippy fmt spike shaders fixtures clean

help:
	@echo "make build [ARCH=arm64]        debug build of the crates (Windows)"
	@echo "make release [ARCH=arm64]      release build"
	@echo "make run [ARGS=--demo]         build and start Ruya"
	@echo "make test                      Linux tests (core, session) + Windows tests (no input)"
	@echo "make test-desktop              tests that open windows on the desktop or inject input:"
	@echo "                               serial, and never while you are typing"
	@echo "make check                     fmt check + clippy + test + the app's self-test"
	@echo "make spike S=s1-panel ARGS=--auto   build and run one Phase 0 spike"
	@echo "make shaders                   recompile GPUI's D3D11 shaders (after a GPUI upgrade)"
	@echo "make fixtures                  regenerate settings.json fixtures with the C# app ($(CSHARP))"

build:
	$(CARGO) build --target $(TARGET)

release:
	$(CARGO) build --release --target $(TARGET)

run: build
	$(BIN)/Ruya.exe $(ARGS)

test: test-linux test-win

test-linux:
	$(ENV) cargo test $(PORTABLE) --target $(LINUX)

test-win:
	tools/wintest.sh $(WINDOWS) $(PORTABLE)

test-desktop:
	tools/wintest.sh $(WINDOWS) -- --ignored --test-threads=1

check:
	$(ENV) cargo fmt $(PORTABLE) $(WINDOWS) --check
	$(CARGO) clippy $(PORTABLE) $(WINDOWS) --all-targets -- -D warnings
	$(MAKE) test
	$(CARGO) build -p ruya-app
	$(BIN)/Ruya.exe --self-test

clippy:
	$(CARGO) clippy $(PORTABLE) $(WINDOWS) --all-targets -- -D warnings

fmt:
	$(ENV) cargo fmt $(PORTABLE) $(WINDOWS)

spike:
	$(CARGO) build -p $(S)
	$(BIN)/$(S).exe $(ARGS)

shaders:
	mkdir -p $(SHADERS)
	cp $$(ls -d $(HOME)/.cargo/registry/src/*/$(GPUI_D3D11))/src/shaders.hlsl $(SHADERS)/
	$(CARGO) build -p gpui-shaders
	$(BIN)/gpui-shaders.exe "$$(wslpath -w $(SHADERS)/shaders.hlsl)" "$$(wslpath -w $(SHADERS))"

fixtures:
	mkdir -p $(FIXTURES)
	dotnet.exe run --project "$$(wslpath -w tools/settings-fixtures/settings-fixtures.csproj)" \
		-p:RuyaCSharp="$$(wslpath -w $(CSHARP))" -- "$$(wslpath -w $(FIXTURES))"

clean:
	$(ENV) cargo clean
