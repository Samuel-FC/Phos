# ProBS — Project Tracking (Trello)

- **Board:** "ProBS" in the **AVIOZ** workspace. It is private.
- **Board URL:** https://trello.com/b/cGOZCpgv/probs
- **Board id (ARI):** `ari:cloud:trello::board/workspace/64f34bd9c99d62307e4314f1/6b1c890a26b4a59770d4ef9f`
- **Workspace (AVIOZ) id:** `ari:cloud:trello::workspace/64f34bd9c99d62307e4314f1`

## Structure
- **Lists (workflow):**
  1. **Backlog**: everything not scheduled yet.
  2. **To Do**: the current milestone.
  3. **In Progress**
  4. **Testing**: merged to `test` and in an rc build.
  5. **Done**: released, or verified on `main`.
  6. **Bugs, Changes and Wishes**: Samuel's inbox. He adds a card whenever he finds a bug or has an idea while using the app. **Keep this list, even when it is empty.**
- **Category labels:** Foundation, Distribution & Updates, Core Model, Render Engine, Outputs, Inputs & Media, Audio, Components, Lyrics, Bible, API & Control, UI/UX, Docs.
- **Milestone labels:** M0 to M8, plus Later.
- **Feedback label** (light orange): cards that came from the Bugs, Changes and Wishes list.
- **Card naming:** `<ID> · <title>`, with IDs as in `PLAN.md` (e.g. `M2-05 · Image source with ImageIO decode and live reload`).
- **Card body:** goal, acceptance criteria and a link to the relevant doc section.

## Working agreement (for humans and Claude sessions)
- When you start a task, move its card to **In Progress**, and say so in the `PROGRESS.md` session log.
- When it is merged to `dev`, keep the card in **In Progress**, or add a comment with the PR link.
- When it is merged to `test` (an rc is published), move the card to **Testing** and comment with the rc version.
- When it is released on `main`, or verified, move the card to **Done**.
- When a milestone is finished, move the next milestone's cards from **Backlog** to **To Do**.

## Feedback inbox (Bugs, Changes and Wishes)
At the start of every session, Claude reads this list. For each new card:
1. Classify it as a bug, change, wish or redesign. Check whether it overlaps with a planned card (PLAN.md), and if so note that on both cards.
2. Ask Samuel multiple-choice questions where the behaviour isn't clear, and record the answers in `REQUIREMENTS.md` "Later decisions".
3. Give it the next `FB-xx` ID: rename it to `FB-xx · <title>`. Keep Samuel's text at the top of the description, and add the type, the batch or milestone it belongs to, the cause or plan, and the acceptance criteria. Add a row to PLAN.md "Feedback".
4. Add the **Feedback** label and a category label, then move it to **To Do** (current batch) or **Backlog** (later), in the agreed order.
5. Bugs that break a live service go first.


For lists use the prefix `ari:cloud:trello::list/workspace/64f34bd9c99d62307e4314f1/`, and for labels `ari:cloud:trello::label/workspace/64f34bd9c99d62307e4314f1/`.

| List | id |
|---|---|
| Backlog | `6b1c891820b7eed3d2b1b742` |
| To Do | `6b1c891964cbcb196f6f8712` |
| In Progress | `6b1c8919750e015f0af1ff5b` |
| Testing | `6b1c891a209ec519dfefcae2` |
| Done | `6b1c891ae1ff500cc6be8ab7` |
| Bugs, Changes and Wishes | `6b1e565a0847f3ff057e772f` |

| Label | Colour | id |
|---|---|---|
| Foundation | green | `6b1c890a26b4a59770d4efe4` |
| Distribution & Updates | lime | `6b1c892e308ab9f0715d6528` |
| Core Model | blue | `6b1c890a26b4a59770d4efe9` |
| Render Engine | purple | `6b1c890a26b4a59770d4efe8` |
| Outputs | red | `6b1c890a26b4a59770d4efe7` |
| Inputs & Media | orange | `6b1c890a26b4a59770d4efe6` |
| Audio | yellow | `6b1c890a26b4a59770d4efe5` |
| Components | sky | `6b1c892f690f85b0f4efa7b7` |
| Lyrics | pink | `6b1c892f46e3698328fbe435` |
| Bible | green_dark | `6b1c893063d321f68c25708a` |
| API & Control | blue_dark | `6b1c8930d03343fefd2e908c` |
| UI/UX | purple_light | `6b1c89315ba5b52989cad48e` |
| Docs | black_light | `6b1c8931efaf590768752edf` |
| M0 Foundation | black | `6b1c893f92b0bed2e6f03f87` |
| M1 Core & UI shell | black | `6b1c893f77d4ba3f9840e485` |
| M2 Render & displays | black | `6b1c89404746191e85844c3a` |
| M3 Components | black | `6b1c894059dd812a26aa42f4` |
| M4 Lyrics | black | `6b1c894117327614f7851305` |
| M5 Bible | black | `6b1c89411e4b0d8b80f39567` |
| M6 API & control | black | `6b1c8942d5e7fbbe191bd091` |
| M7 Pro I/O | black | `6b1c8942afbbe87b8aaf6279` |
| M8 Hardening & v1.0 | black | `6b1c8943feb028a3c9a87b68` |
| Later (post-v1) | black | `6b1c894473b13c974cd518ee` |
| Feedback | orange_light | `6b1eade8022167efbe8d1065` |

Cards are named `<ID> · <title>`. To find one, search the board for its ID, e.g. `M2-05`.

## Card inventory (created 2026-12-12)
93 cards. Each one has exactly one milestone label and one category label.

| Milestone | Cards | List | Trello card numbers |
|---|---|---|---|
| M0 | 16 | To Do | #1–#16 |
| M1 | 13 | Backlog | #17–#29 |
| M2 | 15 | Backlog | #30–#44 |
| M3 | 6 | Backlog | #45–#50 |
| M4 | 8 | Backlog | #51–#58 |
| M5 | 6 | Backlog | #59–#64 |
| M6 | 5 | Backlog | #65–#69 |
| M7 | 9 | Backlog | #70–#78 |
| M8 | 5 | Backlog | #79–#83 |
| Later | 10 | Backlog | #84–#93 |

M0 card descriptions hold the full acceptance criteria. Later cards hold short summaries; `PLAN.md` is the full spec.
