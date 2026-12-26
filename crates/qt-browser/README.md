# quicktube-browser

The in-app browser (section 5.11 of the brief): a program of its own on the system's web view, so the app starts fast
and keeps working without it. `bridge/` (`qt-bridge`) is the small crate the app uses; it links no web view.

## What qt-app has to do

Add `qt-bridge.workspace = true`, and put `quicktube-browser` in the same folder as the app's own program.

1. **Open it**: `qt_bridge::open(link: Option<&str>, dark: bool) -> Result<(), Problem>`. Never on the UI thread: it
   waits until the window is there. `None` shows the start page. A second call opens a tab in the same window.
   On an error show `problem.text()` (English; the Bengali texts are below) and carry on.
2. **Take requests**: the browser starts the app again with `quicktube://browser/<name>`, which reaches the running app
   as any start link does. Before the usual link handling: `if qt_bridge::is_ask(link) { qt_bridge::receive(link) }`.
   `receive` returns `Option<Ask>` and deletes the file; it can be read once. `None`: say nothing, do nothing.
3. **Act on `Ask`**:

| `kind` | What to do |
|---|---|
| `Page` | Look up `page` as if it had been pasted, with `html` as the page's code if it isn't empty. If that finds nothing and `media` isn't empty, use `media`. |
| `Media` | The video that plays: try `media` in order. With `feed` true the page's own code is about other posts, so don't read it first. |
| `File` | Download `media[0]`; name it `file_name`, or take the name from the server if that is `None`. |
| `All` | Bulk download of `links`, called `title`. |

   `title`, `thumbnail`, `seconds` are what the page says; they may be empty. `page` is the referrer. `user_agent` and
   `media[n].cookie` are the headers for that one address only. Never send `cookie` (it is for `page`) anywhere else,
   and drop it when a redirect leaves the site.
4. **Use the sign-ins**: for a look-up, profile or download of `url`, send `qt_bridge::cookies::header(url)` as the
   `Cookie` header if it is `Some`. "Delete cookies" in the settings: `qt_bridge::cookies::forget_all()` (the browser's
   own "Sign out everywhere" also clears the web view's data).
5. **History and saved pages** are in the app's database (`Store::browser_history`, `bookmarks`, `sites`); the browser
   writes there too, so read them again when the app's window gets the focus.

## Start, answers and exit codes

`quicktube-browser [http(s) link]`; any other argument is ignored. Environment: `QT_APP` (the program that gets the
requests; otherwise `quicktube-desktop` beside it), `QT_DARK` (`0` or `1`, used when the theme follows the system). Theme,
accent and language come from `settings.json`, read only.

- It prints `ready` once the window is there, or the link was handed to the open window (exit 0).
- Exit 3: no web view, with a plain message on stderr. 127: the system couldn't load the library. `open` returns
  `Problem::NoWebView` for both.
- Exit 1: anything else, for example no screen (`Problem::Failed`).

## Files, all below `dirs::data()`

- `cookies/<site>.txt`: mode 0600 in a 0700 folder, Netscape format (as curl reads it), one file for each site, for
  example `youtube.com.txt`. Written for the platforms the app knows, the user's own sites, and any site on which
  "Download" or a sign-in window was used. Cookies of "are you human" checks (`cf_clearance` and the like) are left out:
  they were given to this browser, not to the app. A site that insists on them can't be downloaded from.
- `asks/<name>.json`: one request, 0600, deleted when read.
- `browser/`: the web view's own data, the lock and the port for later starts, 0700.

## Bengali for `Problem::text`

The browser's own texts are in `src/texts.rs`. The app shows these four, so they belong in its list:

| English | Bengali |
|---|---|
| The browser window isn't installed. Everything else works; links can still be pasted. | ব্রাউজার উইন্ডো ইনস্টল করা নেই। বাকি সব কাজ করবে; লিংক পেস্ট করা যাবে। |
| The browser window needs WebKitGTK (the package webkit2gtk-4.1), which isn't installed. Everything else works; links can still be pasted. | ব্রাউজার উইন্ডোর জন্য WebKitGTK (webkit2gtk-4.1 প্যাকেজ) দরকার, যা ইনস্টল করা নেই। বাকি সব কাজ করবে; লিংক পেস্ট করা যাবে। |
| The browser window needs Microsoft Edge WebView2, which isn't installed. Everything else works; links can still be pasted. | ব্রাউজার উইন্ডোর জন্য Microsoft Edge WebView2 দরকার, যা ইনস্টল করা নেই। বাকি সব কাজ করবে; লিংক পেস্ট করা যাবে। |
| The browser window couldn't open | ব্রাউজার উইন্ডো খোলা যায়নি |

## Packages

- Building on Fedora: `webkit2gtk4.1-devel gtk3-devel libsoup3-devel` with gcc and pkg-config. On Debian and Ubuntu:
  `libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev`.
- Running: `webkit2gtk4.1` (Fedora) or `libwebkit2gtk-4.1-0` (Debian). Make it a weak dependency (`Recommends`). Videos
  in pages need the GStreamer plugins of the system. Windows needs WebView2, which is part of Windows 11.
- The window's app id is `com.edureminder.quicktube.browser`. Under Wayland the icon comes from a desktop file of that
  name (`NoDisplay=true`, `Icon=` the app's icon).

## Limits

- Built and tried on Linux only (X11 and Wayland). The Windows parts are written but were never compiled.
- Windows: a sign-in window is the system's plain one, and the bar stays when a page goes full screen.
- wry switches off the preview of input methods, so Bengali typed through one appears only when a word is finished.
- `blob:` and streamed videos have no address of their own: the request then carries the page and what it loaded.
- A download that a site starts with a `POST` form is handed over by its address only.

## Trying it

`.dev/browser/go.sh <link> "<steps>"` runs it on a private screen against a small test site.
