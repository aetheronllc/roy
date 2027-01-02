# Microsoft Store

The Store signs the package itself, so Windows shows no warning, and updates it for people.
What the package does differently is in `src-tauri/src/packaged.rs`.

| What | Where |
| --- | --- |
| Manifest and pictures of the package | `store/AppxManifest.xml`, `store/assets` |
| Packing, trying out | `scripts/store-*.ps1`, `e2e/store.mjs` |
| The build | Actions, *Microsoft Store* |
| Words and pictures of the page | `store/listing`, screenshots with `store/shots.py` |

## Once

1. Register the company at <https://storedeveloper.microsoft.com>.
2. In Partner Center, *Apps and games*, *New product*, *MSIX or PWA app*, reserve the name.
3. Open *Product management*, *Product identity*. Copy the values into variables of this repository
   (Settings, *Secrets and variables*, *Actions*, *Variables*). They are not secret.

| Variable | In Partner Center |
| --- | --- |
| `STORE_NAME` | Package/Identity/Name |
| `STORE_PUBLISHER` | Package/Identity/Publisher, starts with `CN=` |
| `STORE_PUBLISHER_DISPLAY` | Package/Properties/PublisherDisplayName |
| `STORE_DISPLAY` | the reserved name, letter for letter |

## Every version

1. Actions, *Microsoft Store*, *Run workflow*. Take `store-upload` and unpack the `.msixbundle`.
2. Partner Center, start a submission, upload it in *Packages*.
3. Change *What's new* in each language, and submit.

The version in the Store is one higher in the first number, 0.4.0 is 1.4.0.0, because the Store does
not accept a zero there. A version can be uploaded only once.

## The first submission

- **Pricing and availability**: all markets, free, no trial.
- **Properties**: category *Utilities & tools*. Privacy policy:
  `https://github.com/aetheronllc/roy/blob/main/docs/privacy.md`. Website:
  `https://github.com/aetheronllc/roy`. Support: `info@aetheron.uz`. Does it access, collect or
  transmit personal information: *Yes*. Roy sends nothing to us, but peers see the IP address, and
  the policy says so.
- **Age ratings**: the questionnaire for a program that is not a game. No violence, sex, drugs,
  gambling, purchases, chat or location. Where it asks whether people can exchange files or content
  with each other, answer *Yes*: that is what a torrent client is for. Answer as things are, a
  rating that does not fit is a reason to take the program down.
- **Packages**: the `.msixbundle`. Only *Windows 10/11 Desktop*.
- **Store listings**: English, Russian, Uzbek, from `store/listing/*.md`.
- **Submission options**: both texts from `store/listing/certification.md`.
