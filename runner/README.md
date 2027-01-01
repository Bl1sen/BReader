# Extension runner

Runs Mihon extensions for the app, as a separate Java program. The app writes one JSON request per line to its input and reads one JSON reply per line from its output.

This folder is a changed copy of the `host` folder of [NanoYomi](https://github.com/SELECT-stupidity-FROM-discord/NanoYomi) at commit `33bc0e9`, under the [Mozilla Public License 2.0](LICENSE). Anyone who gets the program must be able to get the source of this folder too. `src/main/kotlin/dev/mihon/injekt` comes from [mihonapp/injekt](https://github.com/mihonapp/injekt) at `91edab2`, under the [MIT licence](LICENSE-injekt).

What was changed here:

- Everything that passed Cloudflare checks by itself is gone. A site that wants one is reported to the app as `challenge`. The app lets the user pass it in a browser window, and hands over that browser's cookies and user agent with `session`. `forgetSessions` drops them.
- `update` with `"fresh": true` asks the site itself, not the answers kept from the last minutes.
- Web views run hidden in the app, in the WebView2 that comes with Windows. `shouldInterceptRequest` is called for every request a page makes, and its answer is sent back as an `answer` line. JavaScript interfaces return their values the same way. The page's cookies come back to the extensions' client with `cookies`, and `loadUrl` takes the client's cookies along.
- Injekt is built from source, because it is only published on JitPack.

```powershell
./gradlew test installDist
```

This needs JDK 17 or newer. The app finds the result in `runner/build/install/manga-runner` when it is started with `cargo run`.
