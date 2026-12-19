# UI fonts

The fonts of the Phos control window (ADR-014), compiled into the app with
`include_bytes!` in `src/fonts.rs`. Both are licensed under the **SIL Open Font
License 1.1**, whose text sits next to each font. The third-party notices
(About → Licences) list them as well.

| File | Font | Version | Source | Licence |
|---|---|---|---|---|
| `Inter-Regular.ttf`, `Inter-SemiBold.ttf` | Inter (static TTFs from `extras/ttf/`) | 4.1 | https://github.com/rsms/inter/releases/tag/v4.1 (`Inter-4.1.zip`, SHA-256 `9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e`) | `Inter-OFL.txt` |
| `JetBrainsMonoNL-Regular.ttf` | JetBrains Mono NL (the cut without ligatures, from `fonts/ttf/`) | 2.304 | https://github.com/JetBrains/JetBrainsMono/releases/tag/v2.304 (`JetBrainsMono-2.304.zip`, SHA-256 `6f6376c6ed2960ea8a963cd7387ec9d76e3f629125bc33d1fdcd7eb7012f7bbf`) | `JetBrainsMono-OFL.txt` |

Why these files:
- **Static TTFs**, not the variable fonts: two weights of Inter are all the UI needs, and they are smaller than `InterVariable.ttf`.
- **JetBrains Mono NL:** egui shapes text (harfrust), so the regular cut would turn `->`, `>=` or `!=` into ligatures. Timecodes and numbers must show exactly what was typed.

To update a font: download the new official release, replace the files and licence text, update this table, and run the UI snapshot test (DEV_SETUP §6).
