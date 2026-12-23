# Astrolabel: App Store answers

Draft, in the order Apple asks. Nothing here has been submitted.
**You:** marks what only the account owner can fill in or decide.

## 1. Enrollment (developer.apple.com/programs/enroll)

| Question | Answer |
|---|---|
| Entity type | Individual / Sole Proprietor |
| Legal name, address, phone | **You:** exactly as on your ID; no nickname, no P.O. box |
| Payment | **You:** your own credit card; another person's delays enrollment |

## 2. Business section

**You:** accept the latest agreement; no app can be added before that. The
paid-apps agreement, bank and tax forms are for paid apps; this one is free.

EU trader status - **You:** suggested "This is not a trader account" (free
hobby app, no ads or purchases). This is a legal statement about you.

## 3. New App

| Field | Answer |
|---|---|
| Platform | iOS |
| Name | Astrolabel |
| Primary language | English (U.S.) |
| Bundle ID | org.jab.astrolabel |
| SKU | astrolabel-ios |
| User access | Full Access |

If the bundle ID is not in the menu, register it first: developer.apple.com,
Certificates, Identifiers & Profiles, Identifiers, +, App IDs, App, Explicit.
It needs no extra capabilities.

## 4. App Information

| Field | Answer |
|---|---|
| Subtitle (30 max) | Self-locating halftone decoder |
| Primary category | Utilities |
| Secondary category | none |
| Content rights: third-party content? | No (the app includes none; the sample charts are on a web page) |
| License agreement | Apple's standard EULA |

### Age rating

Answer No or None to everything:

- In-app controls: parental controls, age assurance - No
- Unrestricted web access - No. The app has no browser; a link opens in the
  phone's own browser, and only when tapped.
- User-generated content, social media, messaging and chat, shared location,
  advertising - No
- Mature themes, medical or wellness, sexuality, violence, weapons - None
- Gambling, simulated gambling, contests, loot boxes - None / No

## 5. App Privacy

| Field | Answer |
|---|---|
| Privacy policy URL | https://github.com/jeffbreidenbach/astrolabel/blob/main/android/PRIVACY.md |
| Do you collect data from this app? | No, we do not collect data from this app |

Then press Publish; the answers are not live until then.

## 6. Pricing and Availability

Free. All countries and regions except China mainland, which asks for a
security assessment and other filings. Not offered on Macs or Apple Vision Pro
(untested there; the Mac tool comes from Homebrew). Released automatically once
approved.

## 7. Version 1.0

### Promotional text (170 max)

Point your iPhone at a few millimeters of an Astrolabel chart and see exactly where on the picture you are.

### Description (4000 max)

Astrolabel reads Astrolabel charts: printed pictures whose halftone is also a position code. Show the camera a few millimeters of a chart and Astrolabel knows exactly where on the picture it is looking.

FIX VIEW
Aim the crosshair at a chart. Once the app has a fix, the status line says Locked and shows the cell under the crosshair, live, as you move.

CHART VIEW
Everything the camera sees is painted into a picture of the whole chart. Sweep the phone across a print and watch the chart fill in. Pan, zoom and turn with two fingers; double-tap to fit. Clear starts over, and Undo brings it back.

MEASURE
Tap the shutter for a full-resolution photo. Astrolabel measures every cell against the lattice that best fits them all and plots the deviations in color, so lens distortion and print errors show at a glance.

PAYLOADS
A chart can also carry a short link, text or file in its halftone. Astrolabel gathers it as you sweep: tap a link to open it in your browser, copy text to the clipboard, or save a file.

WORKS WITH
• Charts printed on an ordinary laser printer, in black or color
• Charts shown full size on a computer screen

Sample charts to print or show on a screen are linked from the app's menu.

PRIVATE BY DESIGN
No ads, no analytics and no account. The camera is used only to read charts; images are processed on the iPhone and never leave it. Astrolabel sends nothing on its own, but a chart can carry a link: tap it and it opens in your web browser.

### Keywords (100 bytes max)

halftone,chart,position,scanner,print,measure,lens,distortion,camera,calibration,code

### Other fields

| Field | Answer |
|---|---|
| Support URL | https://github.com/jeffbreidenbach/astrolabel/issues |
| Marketing URL | https://jeffbreidenbach.github.io/astrolabel/ |
| Version | 1.0 |
| Copyright | 2026 Jeff Breidenbach |
| Export compliance | already answered in the app: no non-exempt encryption |

### Screenshots

At least one, 1179 x 2556 or 1206 x 2622, PNG or JPEG without transparency.
Still to take on the iPhone 16e (1170 x 2532) and scale up: fix view, Chart
View, Measure. The Android screenshots show the wrong phone; don't use them.

### App Review

| Field | Answer |
|---|---|
| Sign-in required | No |
| Contact name, phone, email | **You** (phone with country code, +1 ...) |
| Attachment | none |

Notes:

Astrolabel reads a special printed chart, so it shows nothing useful without one. Sample charts are at https://github.com/jeffbreidenbach/astrolabel/releases/tag/sample-charts (also linked from the app's menu, Sample charts). To show one on a computer screen instead of printing, open https://jeffbreidenbach.github.io/astrolabel/ there. Please print at 100% (actual size), then point the iPhone at it from about 15 cm (6 inches). The status line changes from Searching to Locked and shows the position under the crosshair. Move the phone across the chart to fill in the small picture at the top left; tap that picture to open Chart View. The app needs no account and works offline. The camera is its only permission.
