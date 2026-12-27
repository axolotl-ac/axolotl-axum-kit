use kit::http::openapi_document;
use serde_json::Value;
use std::collections::BTreeSet;

#[test]
fn path_parameters_and_error_responses_match_the_http_contract() {
    let document = serde_json::to_value(openapi_document()).unwrap();
    for (path, operations) in document["paths"].as_object().unwrap() {
        let placeholders: BTreeSet<_> = path
            .split('/')
            .filter_map(|part| part.strip_prefix('{')?.strip_suffix('}'))
            .collect();
        for (method, operation) in operations.as_object().unwrap() {
            let mut parameters = BTreeSet::new();
            for parameter in operation["parameters"].as_array().into_iter().flatten() {
                if parameter["in"] == "path" {
                    let name = parameter["name"].as_str().unwrap();
                    assert_eq!(parameter["required"], true, "{method} {path} {name}");
                    assert!(
                        parameters.insert(name),
                        "duplicate {name} in {method} {path}"
                    );
                }
            }
            assert_eq!(parameters, placeholders, "{method} {path}");
            for (code, response) in operation["responses"].as_object().unwrap() {
                assert!(
                    response["description"]
                        .as_str()
                        .is_some_and(|text| !text.trim().is_empty()),
                    "missing description for {method} {path} {code}"
                );
                if code.starts_with(['4', '5']) {
                    assert_eq!(
                        response["content"]["application/json"]["schema"]["$ref"],
                        "#/components/schemas/ErrorOutput",
                        "{method} {path} {code}"
                    );
                }
            }
        }
    }
}

#[test]
fn query_parameters_keep_their_location_and_optionality() {
    let document = serde_json::to_value(openapi_document()).unwrap();
    let paths = &document["paths"];
    let check = |operation: &Value, name: &str, required: bool| {
        let parameter = operation["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|parameter| parameter["name"] == name)
            .unwrap();
        assert_eq!(parameter["in"], "query", "{name}");
        assert_eq!(parameter["required"], required, "{name}");
    };
    let sessions = &paths["/api/v1/sessions"]["get"];
    check(sessions, "limit", false);
    check(sessions, "cursor", false);
    let callback = &paths["/api/v1/auth/oidc/{provider}/callback"]["get"];
    check(callback, "state", true);
    check(callback, "code", false);
    check(
        &paths["/api/v1/admin/mail-deliveries"]["get"],
        "account_id",
        false,
    );
    let posts = "/api/v1/organizations/{organization_id}/posts";
    check(&paths[posts]["get"], "state", false);
    check(&paths[format!("{posts}/search")]["get"], "q", true);
    check(
        &paths[format!("{posts}/{{post_id}}")]["delete"],
        "expected_version",
        true,
    );
}
