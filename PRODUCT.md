# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

capta is a native Windows 11 desktop app, not a web page. This schema has no
value for that, so the field holds its default.

## Users

An accountant who takes many screenshots of spreadsheets, documents and
business systems during the day, on Windows with two monitors, and pastes them
into workpapers, mail and reports. Text on the captures and in the notes is
mostly Korean.

## Product Purpose

Take a screenshot of exactly the right part of the screen, mark it up in a few
seconds, and paste it. It replaces Snagit, whose slowness is the reason capta
exists.

## Positioning

Captures follow the elements inside modern apps through UI Automation, and the
editor opens on demand without a browser engine or a .NET runtime.

## Operating Context

The editor opens beside the work, usually over Excel, for one capture at a time.
Several captures are often merged into one image. The result leaves through the
clipboard far more often than as a file.

## Capabilities and Constraints

- Scope, decisions and open questions are in [PLAN.md](PLAN.md).
- Exported images hold only finished pixels, never what a black-out hides.
- Terms: capture, picture (a capture or pasted image inside an edit), mark (box,
  arrow, sticker, balloon, highlight, black-out), library.
- The interface follows the Windows display language (Korean or English) until the user chooses a language.

## Product Principles

1. Nothing between the capture and the paste that isn't needed.
2. Hiding client data must be safe by default and hard to undo by accident.
3. Familiar tools work the way they do in Snagit.
4. Everything can be undone, and nothing is lost by closing a window.
