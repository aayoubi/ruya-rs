# Ruya (Rust). Builds Windows binaries from WSL with cargo-xwin; runs them through WSL interop.
SHELL := /bin/bash
export CARGO_TARGET_DIR ?= $(HOME)/.cache/rsruya-target
export XWIN_ACCEPT_LICENSE := 1
TARGET := x86_64-pc-windows-msvc
CARGO := . $(HOME)/.cargo/env && cargo xwin
BIN := $(CARGO_TARGET_DIR)/$(TARGET)/debug

.PHONY: help build spike shaders clippy fmt clean
GPUI_D3D11 := gpui_renderer_d3d11-0.3.0
SHADERS := shaders/$(GPUI_D3D11)
help:
	@echo "make build                     build the workspace (Windows x64)"
	@echo "make spike S=s1-panel ARGS=--auto   build and run one spike"
	@echo "make shaders                   recompile GPUI's D3D11 shaders (after a GPUI upgrade)"
	@echo "make clippy | fmt | clean"

build:
	$(CARGO) build --workspace

spike:
	$(CARGO) build -p $(S)
	$(BIN)/$(S).exe $(ARGS)

clippy:
	$(CARGO) clippy --workspace -- -D warnings

fmt:
	. $(HOME)/.cargo/env && cargo fmt --all

clean:
	. $(HOME)/.cargo/env && cargo clean

shaders:
	mkdir -p $(SHADERS)
	cp $$(ls -d $(HOME)/.cargo/registry/src/*/$(GPUI_D3D11))/src/shaders.hlsl $(SHADERS)/
	$(CARGO) build -p gpui-shaders
	$(BIN)/gpui-shaders.exe "$$(wslpath -w $(SHADERS)/shaders.hlsl)" "$$(wslpath -w $(SHADERS))"
