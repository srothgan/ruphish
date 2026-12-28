//! What the built-in Viewer role may do, checked on every declared API operation.
use super::super::auth_process::{bootstrap, browser, post as submit, sign_in};
use super::*;
use reqwest::{
    Method,
    blocking::{Client, Response},
};
use std::collections::{BTreeMap, BTreeSet};

const ADMIN: &str = "synthetic-bootstrap-token";
const PASSWORD: &str = "viewer-fixture-password";
/// Stored credentials that no response may contain.
const SECRETS: [&str; 3] = [
    "SMTP-SECRET-CANARY",
    "HOOK-SECRET-CANARY",
    "MAILBOX-SECRET-CANARY",
];

/// Method and route pattern of every API operation declared in the HTTP sources, so an endpoint
/// added later is missing from the tests that compare against this until it is called there.
pub(super) fn declared_operations() -> BTreeSet<(String, String)> {
    fn collect(directory: &Path, operations: &mut BTreeSet<(String, String)>) {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect(&path, operations);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let source = std::fs::read_to_string(path).unwrap();
                for call in source.split(".route(").skip(1) {
                    let mut depth = 1;
                    let end = call
                        .find(|c| {
                            depth += match c {
                                '(' => 1,
                                ')' => -1,
                                _ => 0,
                            };
                            depth == 0
                        })
                        .unwrap();
                    let Some((_, declared)) = call[..end].split_once('"') else {
                        continue;
                    };
                    let (pattern, handlers) = declared.split_once('"').unwrap();
                    if !pattern.starts_with("/api/") {
                        continue;
                    }
                    let methods: Vec<_> = ["get", "post", "put", "delete", "patch"]
                        .into_iter()
                        .filter(|method| handlers.contains(&format!("{method}(")))
                        .collect();
                    assert!(!methods.is_empty(), "no method found for {pattern}");
                    for method in methods {
                        operations.insert((method.to_uppercase(), pattern.to_owned()));
                    }
                }
            }
        }
    }
    let mut operations = BTreeSet::new();
    collect(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../ruphish-http/src"),
        &mut operations,
    );
    assert!(!operations.is_empty());
    operations
}

/// Every stored row except login sessions, which each browser request may renew.
fn stored(directory: &Path) -> BTreeMap<String, Vec<String>> {
    use sqlx::Row;
    let tables = database(
        directory,
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name<>'ruphish_sessions'",
    );
    tables
        .iter()
        .map(|table| {
            let table: String = table.get(0);
            let columns: Vec<String> = database(
                directory,
                &format!("SELECT name FROM pragma_table_info('{table}')"),
            )
            .iter()
            .map(|column| format!("quote(\"{}\")", column.get::<String, _>(0)))
            .collect();
            let rows = database(
                directory,
                &format!(
                    "SELECT concat_ws('|',{}) FROM \"{table}\" ORDER BY 1",
                    columns.join(",")
                ),
            );
            (table, rows.iter().map(|row| row.get(0)).collect())
        })
        .collect()
}

struct Operation {
    method: &'static str,
    pattern: &'static str,
    path: String,
    body: Value,
    revision: i64,
}
fn operation(
    method: &'static str,
    pattern: &'static str,
    path: impl Into<String>,
    body: Value,
) -> Operation {
    Operation {
        method,
        pattern,
        path: path.into(),
        body,
        revision: 1,
    }
}

/// The two ways a Viewer reaches the API.
enum Caller<'a> {
    Key(&'a Client, &'a str),
    Session(&'a Client, String),
}
impl Caller<'_> {
    fn call(&self, base: &str, operation: &Operation) -> Response {
        let url = format!("{base}{}", operation.path);
        let method: Method = operation.method.parse().unwrap();
        let mut request = match self {
            Self::Key(client, key) => client.request(method, url).bearer_auth(key),
            Self::Session(client, token) => client
                .request(method, url)
                .header("x-csrf-token", token)
                .header("origin", base),
        };
        if matches!(operation.method, "PUT" | "DELETE") {
            request = request.header("if-match", format!("\"{}\"", operation.revision));
        }
        if operation.method == "POST" {
            request = request.header("idempotency-key", "viewer-operation-0001");
        }
        match &operation.body {
            Value::Null => request,
            Value::String(csv) => request
                .header("content-type", "multipart/form-data; boundary=viewer")
                .body(format!(
                    "--viewer\r\nContent-Disposition: form-data; name=\"file\"; filename=\"group.csv\"\r\nContent-Type: text/csv\r\n\r\n{csv}\r\n--viewer--\r\n"
                )),
            body => request.json(body),
        }
        .send()
        .unwrap()
    }
}

/// Every API operation as a Viewer, with an API key and in a browser. Reads and downloads work
/// without revealing a stored credential. Everything else is refused, although each request is
/// valid, and neither changes a stored row nor connects to a configured service.
#[test]
fn viewer_reads_shared_work_and_cannot_change_or_trigger_anything() {
    let directory = workspace();
    let (mut process, base) = start(&directory, &["--disable-mailer"]);
    let service = TcpListener::bind("127.0.0.1:0").unwrap();
    service.set_nonblocking(true).unwrap();
    let address = service.local_addr().unwrap();
    let hook_url = format!("http://{address}/hook");

    let settings = read(&base, "/api/settings");
    let mut policy = settings["policy"].clone();
    policy["webhooks_enabled"] = json!(true);
    policy["reporting_mailboxes_enabled"] = json!(true);
    client()
        .put(format!("{base}/api/settings"))
        .bearer_auth(ADMIN)
        .header("if-match", settings["revision"].to_string())
        .json(&json!({"policy":policy}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap();
    let settings_revision = read(&base, "/api/settings")["revision"].as_i64().unwrap();

    // Shared work, including one of everything a refused operation could affect.
    let config = resources(&base, &address.to_string());
    let review = post(&base, "/api/campaigns/prepare", &config);
    let mut campaign = config.clone();
    campaign["selection"] = reviewed_selection(&review);
    campaign["policy"] = review["policy"].clone();
    let launched = post(&base, "/api/campaigns/", &campaign)["id"].clone();
    let learning = post(
        &base,
        "/api/learning-pages/",
        &json!({"name":"Learning","html":"<h1>Learn</h1>"}),
    );
    let profile = json!({"name":"Secret sender","host":address.to_string(),"username":"service","password":SECRETS[0],"from_address":"training@example.test"});
    let smtp = post(&base, "/api/smtp/", &profile)["id"].clone();
    let hook = json!({"name":"Receiver","url":hook_url,"secret":SECRETS[1],"is_active":false,"revision":1});
    let mut new_hook = hook.clone();
    new_hook["revision"] = Value::Null;
    let hook_id = post(&base, "/api/webhooks/", &new_hook)["id"].clone();
    let mailbox = json!({"name":"Reports","enabled":false,"host":"127.0.0.1","port":address.port(),"username":"service","password":SECRETS[2],"tls":true,"folder":"INBOX","frequency":60,"revision":1});
    let mut new_mailbox = mailbox.clone();
    new_mailbox["revision"] = Value::Null;
    let mailbox_id = post(&base, "/api/reporting-mailboxes/", &new_mailbox)["id"].clone();
    let draft: Value = client()
        .post(format!("{base}/api/campaign-drafts"))
        .bearer_auth(ADMIN)
        .header("idempotency-key", "viewer-fixture-draft")
        .json(&json!({"configuration":config,"step":3}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap();
    let draft_path = format!("/api/campaign-drafts/{}", draft["id"]);
    let closure = post(&base, "/api/campaigns/complete-all/preview", &Value::Null);
    let delivery = read(&base, &format!("/api/campaigns/{launched}/delivery"));
    let item = &delivery["items"][0];
    let reference = item["participant"]["reference"].as_str().unwrap();
    let domain = read(&base, "/api/domains/")[0].clone();
    let viewer = post(
        &base,
        "/api/users/",
        &json!({"username":"viewer","password":PASSWORD,"role":"viewer"}),
    );
    let id = |value: &Value| value["id"].clone();
    let group = id(&config["selection"]["groups"][0]);
    let template = id(&config["selection"]["template"]);
    let page = id(&config["selection"]["page"]);
    let campaign_path = format!("/api/campaigns/{launched}");
    let delivery_path = format!("{campaign_path}/delivery/{reference}");
    let events_path = format!("{campaign_path}/participants/{reference}/events");
    let hook_path = format!("/api/webhooks/{hook_id}");
    let mailbox_path = format!("/api/reporting-mailboxes/{mailbox_id}");
    let own_account = format!("/api/users/{}", viewer["id"]);

    let get = |pattern, path: String| operation("GET", pattern, path, Value::Null);
    let mut allowed = vec![
        get("/api/users/{id}", own_account.clone()),
        get("/api/smtp/{id}/tests", format!("/api/smtp/{smtp}/tests")),
        get(
            "/api/groups/{id}/summary",
            format!("/api/groups/{group}/summary"),
        ),
        get(
            "/api/groups/{id}/download",
            format!("/api/groups/{group}/download"),
        ),
        get("/api/campaign-drafts", "/api/campaign-drafts".into()),
        get("/api/campaign-drafts/{id}", draft_path.clone()),
        get("/api/domains/", "/api/domains/".into()),
        get("/api/domains/validated/", "/api/domains/validated/".into()),
        get(
            "/api/domains/{id}",
            format!("/api/domains/{}", domain["id"]),
        ),
        get("/api/webhooks/", "/api/webhooks/".into()),
        get("/api/webhooks/{id}", hook_path.clone()),
        get(
            "/api/reporting-mailboxes/",
            "/api/reporting-mailboxes/".into(),
        ),
        get("/api/reporting-mailboxes/{id}", mailbox_path.clone()),
        get("/api/overview", "/api/overview".into()),
        get("/api/overview/posture", "/api/overview/posture".into()),
        get("/api/campaigns/", "/api/campaigns/".into()),
        get(
            "/api/campaigns/directory",
            "/api/campaigns/directory".into(),
        ),
        get("/api/campaigns/summary", "/api/campaigns/summary".into()),
        get("/api/campaigns/overview", "/api/campaigns/overview".into()),
        get("/api/campaigns/{id}", campaign_path.clone()),
        get(
            "/api/campaigns/{id}/draft",
            format!("{campaign_path}/draft"),
        ),
        get(
            "/api/campaigns/{id}/summary",
            format!("{campaign_path}/summary"),
        ),
        get(
            "/api/campaigns/{id}/context",
            format!("{campaign_path}/context"),
        ),
        get(
            "/api/campaigns/{id}/delivery",
            format!("{campaign_path}/delivery"),
        ),
        get(
            "/api/campaigns/{id}/delivery/{participant}/attempts",
            format!("{delivery_path}/attempts"),
        ),
        get(
            "/api/campaigns/{campaign}/participants/{participant}/events",
            events_path.clone(),
        ),
        get(
            "/api/campaigns/{id}/results",
            format!("{campaign_path}/results"),
        ),
        get(
            "/api/campaigns/{id}/export",
            format!("{campaign_path}/export?format=csv&scope=recipients"),
        ),
        get(
            "/api/campaigns/{id}/export",
            format!("{campaign_path}/export?format=xlsx&scope=all"),
        ),
    ];
    let preview = json!({"html":"<h1>Training</h1>"});
    let user = json!({"username":"changed","role":"viewer"});
    let domain_edit = json!({"name":"Changed","origin":domain["origin"],"enabled":false,"revision":domain["revision"]});
    let draft_body =
        json!({"configuration":{"name":"Changed"},"step":1,"revision":draft["revision"]});
    let mut denied = vec![
        get("/api/users/", "/api/users/".into()),
        get("/api/users/{id}", "/api/users/1".into()),
        operation(
            "POST",
            "/api/users/",
            "/api/users/",
            json!({"username":"created","password":PASSWORD,"role":"admin"}),
        ),
        operation("PUT", "/api/users/{id}", own_account.clone(), user.clone()),
        operation("PUT", "/api/users/{id}", "/api/users/1", user),
        operation(
            "DELETE",
            "/api/users/{id}",
            own_account.clone(),
            Value::Null,
        ),
        operation("DELETE", "/api/users/{id}", "/api/users/1", Value::Null),
        operation(
            "POST",
            "/api/smtp/{id}/tests",
            format!("/api/smtp/{smtp}/tests"),
            json!({"id":"viewer-profile-test-1","revision":1,"kind":"email","email":"person@example.test"}),
        ),
        operation(
            "POST",
            "/api/pages/preview",
            "/api/pages/preview",
            preview.clone(),
        ),
        operation(
            "POST",
            "/api/pages/validate",
            "/api/pages/validate",
            preview.clone(),
        ),
        operation(
            "POST",
            "/api/learning-pages/validate",
            "/api/learning-pages/validate",
            preview.clone(),
        ),
        operation(
            "POST",
            "/api/learning-pages/preview",
            "/api/learning-pages/preview",
            preview.clone(),
        ),
        operation(
            "POST",
            "/api/import/group",
            "/api/import/group",
            json!("Email,First Name,Last Name,Position\r\nperson@example.test,Test,Person,Staff"),
        ),
        operation(
            "POST",
            "/api/import/group/review",
            "/api/import/group/review",
            json!({"content":"Email\r\nperson@example.test"}),
        ),
        operation(
            "POST",
            "/api/import/email",
            "/api/import/email",
            json!({"content":"Subject: Training\r\n\r\nHello"}),
        ),
        operation(
            "POST",
            "/api/import/site",
            "/api/import/site",
            json!({"url":format!("http://{address}/")}),
        ),
        operation(
            "POST",
            "/api/import/page-bundle",
            "/api/import/page-bundle",
            json!({"content":"UEsFBgAAAAAAAAAAAAAAAAAAAAAAAA=="}),
        ),
        operation("POST", "/api/util/preview", "/api/util/preview", preview),
        operation(
            "POST",
            "/api/util/send_test_email",
            "/api/util/send_test_email",
            json!({"smtp":{"source":"saved","id":smtp},"email":"person@example.test"}),
        ),
        operation(
            "POST",
            "/api/util/test_connection",
            "/api/util/test_connection",
            json!({"id":smtp,"name":"Secret sender","host":address.to_string(),"username":"service","from_address":"training@example.test"}),
        ),
        operation(
            "POST",
            "/api/campaign-drafts",
            "/api/campaign-drafts",
            json!({"configuration":{"name":"Created"},"step":1}),
        ),
        operation(
            "POST",
            "/api/campaign-drafts/prepare",
            "/api/campaign-drafts/prepare",
            config.clone(),
        ),
        operation(
            "PUT",
            "/api/campaign-drafts/{id}",
            draft_path.clone(),
            draft_body,
        ),
        operation(
            "DELETE",
            "/api/campaign-drafts/{id}",
            format!("{draft_path}?revision={}", draft["revision"]),
            Value::Null,
        ),
        operation(
            "POST",
            "/api/campaign-drafts/{id}/launch",
            format!("{draft_path}/launch"),
            json!({"revision":draft["revision"],"campaign":campaign}),
        ),
        operation(
            "POST",
            "/api/campaigns/",
            "/api/campaigns/",
            campaign.clone(),
        ),
        operation(
            "POST",
            "/api/campaigns/prepare",
            "/api/campaigns/prepare",
            config.clone(),
        ),
        operation(
            "POST",
            "/api/campaigns/test",
            "/api/campaigns/test",
            json!({"campaign":campaign,"email":"person@example.test"}),
        ),
        operation(
            "DELETE",
            "/api/campaigns/{id}",
            campaign_path.clone(),
            Value::Null,
        ),
        operation(
            "POST",
            "/api/campaigns/{id}/complete",
            format!("{campaign_path}/complete"),
            Value::Null,
        ),
        operation(
            "PUT",
            "/api/campaigns/{id}/completion-deadline",
            format!("{campaign_path}/completion-deadline"),
            json!({"complete_by_date":"2035-01-01T00:00:00Z"}),
        ),
        operation(
            "DELETE",
            "/api/campaigns/{id}/completion-deadline",
            format!("{campaign_path}/completion-deadline"),
            Value::Null,
        ),
        operation(
            "POST",
            "/api/campaigns/{id}/delivery/{participant}",
            delivery_path,
            json!({"generation":item["generation"],"action":"retry"}),
        ),
        operation(
            "POST",
            "/api/campaigns/{campaign}/participants/{participant}/events",
            events_path,
            json!({"request_id":"viewer-correction-0001","event_id":null,"revision":0,"action":"add","value":{"kind":"email_reported","time":"2030-01-01T00:00:00Z","presence":{}}}),
        ),
        operation(
            "POST",
            "/api/campaigns/complete-all/preview",
            "/api/campaigns/complete-all/preview",
            Value::Null,
        ),
        operation(
            "POST",
            "/api/campaigns/complete-all",
            "/api/campaigns/complete-all",
            json!({"token":closure["token"],"confirmation":"CLOSE ALL"}),
        ),
        operation(
            "POST",
            "/api/domains/",
            "/api/domains/",
            json!({"name":"Created","origin":"https://created.example.test","enabled":true,"revision":null}),
        ),
        operation(
            "PUT",
            "/api/domains/{id}",
            format!("/api/domains/{}", domain["id"]),
            domain_edit,
        ),
        operation(
            "POST",
            "/api/domains/{id}/verify",
            format!("/api/domains/{}/verify", domain["id"]),
            Value::Null,
        ),
        Operation {
            revision: domain["revision"].as_i64().unwrap(),
            ..operation(
                "DELETE",
                "/api/domains/{id}",
                format!("/api/domains/{}", domain["id"]),
                Value::Null,
            )
        },
        operation("POST", "/api/webhooks/", "/api/webhooks/", new_hook),
        operation("PUT", "/api/webhooks/{id}", hook_path.clone(), hook),
        operation(
            "DELETE",
            "/api/webhooks/{id}",
            hook_path.clone(),
            Value::Null,
        ),
        operation(
            "POST",
            "/api/webhooks/{id}/validate",
            format!("{hook_path}/validate"),
            Value::Null,
        ),
        operation(
            "POST",
            "/api/reporting-mailboxes/",
            "/api/reporting-mailboxes/",
            new_mailbox,
        ),
        operation(
            "PUT",
            "/api/reporting-mailboxes/{id}",
            mailbox_path.clone(),
            mailbox,
        ),
        operation(
            "DELETE",
            "/api/reporting-mailboxes/{id}",
            mailbox_path.clone(),
            Value::Null,
        ),
        operation(
            "POST",
            "/api/reporting-mailboxes/{id}/validate",
            format!("{mailbox_path}/validate"),
            Value::Null,
        ),
        operation(
            "POST",
            "/api/reporting-mailboxes/{id}/check",
            format!("{mailbox_path}/check"),
            Value::Null,
        ),
        operation(
            "POST",
            "/api/reporting-mailboxes/{id}/resume",
            format!("{mailbox_path}/resume"),
            json!({"revision":1}),
        ),
        get("/api/settings", "/api/settings".into()),
        Operation {
            revision: settings_revision,
            ..operation(
                "PUT",
                "/api/settings",
                "/api/settings",
                json!({"policy":settings["policy"]}),
            )
        },
        get("/api/starter-templates/", "/api/starter-templates/".into()),
        get(
            "/api/starter-templates/{id}",
            "/api/starter-templates/unknown".into(),
        ),
    ];
    for (family, id, body) in [
        (
            "groups",
            group,
            json!({"name":"Changed","targets":[{"email":"changed@example.test"}]}),
        ),
        (
            "templates",
            template,
            json!({"name":"Changed","subject":"Changed","text":"{{.URL}}"}),
        ),
        (
            "pages",
            page,
            json!({"name":"Changed","html":"<p>Changed</p>"}),
        ),
        (
            "learning-pages",
            learning["id"].clone(),
            json!({"name":"Changed","html":"<p>Changed</p>"}),
        ),
        ("smtp", smtp.clone(), profile),
    ] {
        let path = format!("/api/{family}/{id}");
        let mut edit = body.clone();
        edit["id"] = id;
        allowed.extend([
            get("/api/{family}/", format!("/api/{family}/")),
            get("/api/{family}/summary", format!("/api/{family}/summary")),
            get("/api/{family}/{{id}}", path.clone()),
        ]);
        denied.extend([
            operation("POST", "/api/{family}/", format!("/api/{family}/"), body),
            operation("PUT", "/api/{family}/{{id}}", path.clone(), edit),
            operation("DELETE", "/api/{family}/{{id}}", path, Value::Null),
        ]);
    }

    let key = viewer["api_key"].as_str().unwrap();
    let (machine, person) = (browser(), browser());
    assert_eq!(sign_in(&person, &base, "viewer", PASSWORD).status(), 200);
    let session = bootstrap(&person, &base);
    assert_eq!(session["user"]["permissions"], json!(["view_objects"]));
    let token = session["csrf_token"].as_str().unwrap().to_owned();
    let before = stored(directory.path());
    for (channel, caller) in [
        ("API key", Caller::Key(&machine, key)),
        ("browser", Caller::Session(&person, token)),
    ] {
        for operation in &allowed {
            let response = caller.call(&base, operation);
            let status = response.status();
            let body = String::from_utf8_lossy(&response.bytes().unwrap()).into_owned();
            let name = format!("{channel}: {} {}", operation.method, operation.path);
            assert_eq!(status, 200, "{name}: {body}");
            for secret in SECRETS {
                assert!(!body.contains(secret), "{secret} in {name}");
            }
        }
        for operation in &denied {
            let response = caller.call(&base, operation);
            let status = response.status();
            let body = response.text().unwrap();
            let name = format!("{channel}: {} {}", operation.method, operation.path);
            assert_eq!(status, 403, "{name}: {body}");
            let body: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(body["code"], "AUTH_FORBIDDEN", "{name}");
        }
    }
    assert_eq!(
        submit(
            &person,
            &base,
            "/auth/impersonate",
            &[("username", "admin")]
        )
        .status(),
        403
    );
    assert_eq!(stored(directory.path()), before);
    assert_eq!(
        service.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock,
        "a refused operation connected to a configured service"
    );

    // Redirects to the canonical collection path do nothing by themselves, and replacing one's own
    // API key is covered with the other personal operations.
    let mut called: BTreeSet<(String, String)> = allowed
        .iter()
        .chain(&denied)
        .map(|operation| (operation.method.into(), operation.pattern.into()))
        .collect();
    for pattern in ["/api/campaigns", "/api/users", "/api/{family}"] {
        for method in ["GET", "POST"] {
            called.insert((method.into(), pattern.into()));
        }
    }
    called.insert(("POST".into(), "/api/reset".into()));
    assert_eq!(called, declared_operations());
    process.stop();
}

/// Credentials and preferences belong to the account, whatever its role may change elsewhere.
#[test]
fn viewer_manages_their_own_credentials_and_preferences() {
    let directory = workspace();
    let mut process = Process::start(directory.path(), "admin");
    let base = format!("http://{}", process.ready()["admin"].as_str().unwrap());
    super::super::auth_process::setup(&browser(), &base);
    let viewer = post(
        &base,
        "/api/users/",
        &json!({"username":"viewer","password":PASSWORD,"role":"viewer"}),
    );
    let account = format!("{base}/api/users/{}", viewer["id"]);
    let person = browser();
    let status = |key: &str| {
        client()
            .get(&account)
            .bearer_auth(key)
            .send()
            .unwrap()
            .status()
            .as_u16()
    };
    let replaced = |response: Response| {
        assert_eq!(response.status(), 200);
        response.json::<Value>().unwrap()["data"]
            .as_str()
            .unwrap()
            .to_owned()
    };

    // The old key stops working at once, and the replacement grants nothing more.
    let original = viewer["api_key"].as_str().unwrap();
    let second = replaced(
        client()
            .post(format!("{base}/api/reset"))
            .bearer_auth(original)
            .send()
            .unwrap(),
    );
    assert_eq!((status(original), status(&second)), (401, 200));
    assert_eq!(sign_in(&person, &base, "viewer", PASSWORD).status(), 200);
    let third = replaced(submit(&person, &base, "/api/reset", &[]));
    assert_eq!((status(&second), status(&third)), (401, 200));
    let refused = client()
        .post(format!("{base}/api/groups/"))
        .bearer_auth(&third)
        .json(&json!({"name":"Refused","targets":[{"email":"person@example.test"}]}))
        .send()
        .unwrap();
    assert_eq!(refused.status(), 403);
    assert_eq!(read(&base, "/api/users/1")["api_key"], ADMIN);

    let token = bootstrap(&person, &base)["csrf_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let saved = person
        .put(format!("{base}/internal/preferences"))
        .header("origin", &base)
        .header("x-csrf-token", token)
        .json(&json!({"language":"de"}))
        .send()
        .unwrap();
    assert_eq!(saved.status(), 200);
    assert_eq!(bootstrap(&person, &base)["preferences"]["language"], "de");
    let changed = submit(
        &person,
        &base,
        "/internal/password",
        &[
            ("current_password", PASSWORD),
            ("new_password", "viewer-replacement-password"),
            ("confirm_new_password", "viewer-replacement-password"),
        ],
    );
    assert_eq!(changed.status(), 200);
    let again = browser();
    assert_eq!(sign_in(&again, &base, "viewer", PASSWORD).status(), 401);
    assert_eq!(
        sign_in(&again, &base, "viewer", "viewer-replacement-password").status(),
        200
    );
    process.stop();
}
