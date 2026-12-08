# Logo

| File | Use |
|---|---|
| `mark.svg`, `mark.png` | The badge alone: an H whose bar is an arch, the loop that carries a lesson from one session to the next |
| `logo.svg` | Badge and name, for a light background |
| `logo-dark.svg` | Badge and name, for a dark background |
| `app-icon.svg` | The badge with the margin a macOS app icon keeps; `menubar/AppIcon.icns` is made from it |

Colours: the badge is `#5046e5` on any background. The name is `#0b0e16` and `#4b5464` on light, `#eef1f8` and `#a7b0c2` on dark, where the arch letter is `#8b84ff`.
The name is set in Schibsted Grotesk (Bold and Medium, SIL Open Font License) and saved as outlines, so the files need no font.

The look follows Ephor's (ephor.dev) at the owner's request: a rounded-square badge with a white line drawing, and a bold grotesque name with one letter drawn as an accent stroke. The drawing, the letter and the colour are our own.

## Remaking the files

```sh
uv run --with fonttools python docs/brand/make_logo.py SchibstedGrotesk-Bold.ttf SchibstedGrotesk-Medium.ttf
swift docs/brand/render.swift docs/brand/mark.svg docs/brand/mark.png 512
```

For the app icon, render `app-icon.svg` at 16, 32, 128, 256 and 512 points (and twice each) into an `AppIcon.iconset` folder, then `iconutil -c icns AppIcon.iconset -o menubar/AppIcon.icns`.
