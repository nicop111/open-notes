# 0003 – No Google Play services

- Status: decided
- Date: 2026-10-18

## Context

The first document scanner used ML Kit, which requires Google Play services.

## Decision

The Android client must not depend on Google Play services (the scanner is built in). Prefer
self-contained implementations on other platforms too, so the app works on de-Googled devices and
can be self-hosted.
