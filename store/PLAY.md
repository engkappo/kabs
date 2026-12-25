# Publishing Kabs on Google Play

What is already prepared, and the steps only the account owner can do. Rules
were checked on 26 December 2026; Play Console has the current ones.

## Ready in this repository

| What Play asks for | Where |
| --- | --- |
| App bundle (`.aab`), targeting Android 16 (API 36) | the `play-bundle` download of a successful "Build" run on GitHub |
| App icon 512 × 512 | `store/icon-512.png` |
| Feature graphic 1024 × 500 | `store/feature-1024x500.png` |
| Phone screenshots | the `android-screens` download of the same run |
| Name and descriptions, English and Arabic | `store/listing/` |
| Privacy policy address | <https://github.com/engkappo/kabs/blob/main/PRIVACY.md> |

GitHub deletes run downloads after 90 days.

## Your steps

### 1. Open a developer account

At <https://play.google.com/console>. There is a one-time fee and an identity
check.

A **personal** account created after 13 November 2023 must run a closed test
with at least 12 testers, opted in for 14 days in a row, before it can publish
to everyone
([Google's rule](https://support.google.com/googleplay/android-developer/answer/14151465)).
An **organization** account is not asked to, but needs a D-U-N-S number.

The developer name is **TechSense**. If TechSense is a registered company, open
an organization account; if not, a personal account can still show that name.

The listing shows a contact email. Use an address you are happy to make public.

### 2. Create the app

App, free. The package name `io.github.engkappo.kabs` comes from the bundle and
can never be changed after the first upload. It is based on the GitHub account
rather than on TechSense because TechSense has no web domain.

### 3. Choose the signing key (at the first release)

Your `kabs.p12` signs what you upload. Play signs what phones install with an
"app signing key":

- **Let Google make it** (the default, simplest). A copy installed from Play and
  the APK from GitHub then have different signatures, so one cannot update the
  other.
- **Give Play your own key** (`Change app signing key` > export from a key
  store, using Google's PEPK tool). Both copies then update each other, and
  Google holds a copy of your key.

### 4. App content

| Question | Answer |
| --- | --- |
| Privacy policy | the address above |
| Data safety | no data collected, no data shared |
| Ads | no |
| Content rating | utility app, nothing objectionable |
| Target audience | 13 and over |

**All files access declaration.** This is the part most likely to be refused.
Google names file managers as a permitted use but does not name archivers
([policy](https://support.google.com/googleplay/android-developer/answer/10467955)).
Text you can use:

> Kabs is a file archiver. Its core purpose is to browse folders in shared
> storage and compress, extract, test, repair and edit archives where they are.
> The Storage Access Framework is not sufficient: extracting writes whole folder
> trees beside an archive, split archives create several files next to each
> other, and editing an archive writes a new file and swaps it for the old one.

If it is refused, the app has to be rebuilt around Android's file picker.

### 5. Test, then publish

1. Testing > Closed testing: create a track and upload the `.aab`.
2. Add your testers' Google account emails and send them the opt-in link.
3. After 14 days with 12 testers still opted in, use **Apply for production** on
   the Dashboard. Google usually answers within seven days.

## Later updates

Raise the version in `Cargo.toml` (and the other places that repeat it), push,
and upload the new `.aab`. Play refuses a version number it has seen before.
