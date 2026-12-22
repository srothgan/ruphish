# Public demo

Static build of the real administration UI. Sign in with **demo / demodemo**. Campaign drafts are kept only in memory until reload, so Continue, Back, Save, reopening and deletion work across client-side navigation. Profile-test results and the sender-test policy also last only until reload. Other resource writes and external actions are simulated. **Simulate launch** (**Kampagnenstart simulieren** in German) opens a clearly identified sample campaign and never sends mail. Reloading restores the original samples; draft inputs never enter browser storage or a backend.

Step 4 previews the selected email's existing HTML, subject and plain text. Template expressions remain unfilled. The existing isolated email preview keeps links inactive; no landing-page preview or backend rendering is involved.

From the repository root, with the [pinned development tools](../docs/contributing/development-setup/index.md) installed:

```sh
npm ci --prefix crates/ruphish-ui/web
node crates/ruphish-ui/web/build-demo.mjs
trunk build --locked --features demo crates/ruphish-ui/web/generated/index.html
node demo/serve.mjs
```

Open `http://127.0.0.1:8080`. Stop with Ctrl+C. The completed artifact is `dist/admin`; rebuild with `trunk build --locked` before using that directory for the normal application.

See the [demo development guide](../docs/contributing/development-guides/public-demo.md) for architecture, dataset ownership and GitHub-to-Vercel deployment setup, and [validation](../docs/contributing/testing/validation-commands.md#public-demo) for test commands. Local preview uses the development build; CI packages an optimized artifact for deployment. Visual review remains a user task.

To use the same sample data in the normal application, with stored changes and its own login, see [start with sample data](../docs/contributing/development-setup/index.md#start-with-sample-data).
