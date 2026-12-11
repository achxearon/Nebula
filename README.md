<p align="center">
  <img src="assets/banner-muted.svg" alt="Nebula banner" width="100%">
</p>

A fast, lightweight Minecraft launcher written in Rust, with Microsoft sign-in, Modrinth support, and mod loaders.

## Features

- Microsoft account sign-in with secure local token storage.
- Minecraft 1.21.11 and newer, including the latest releases.
- Fabric, Quilt, NeoForge, and Forge installation, using the exact loader version a modpack requests.
- Modrinth mod search, install with required dependencies, removal, and update checks.
- Modpack import: `.mrpack` files from disk or URL, including drag-and-drop onto the window. Each pack gets its own instance with its loader, mods, configs, and overrides.
- Mod management per instance, including imported packs.

CurseForge modpacks are not supported yet: importing them requires a CurseForge API key.
