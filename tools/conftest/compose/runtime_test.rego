# `conftest verify --policy tools/conftest/compose`: each test plants one incident in a parsed
# Compose document or shows an accepted form.
package compose

import rego.v1

digest := "@sha256:0000000000000000000000000000000000000000000000000000000000000000"

good := {"services": {
	"api": {
		"image": concat("", ["example/api:1.2", digest]),
		"ports": ["127.0.0.1:${API_PORT:-18080}:8080", "${API_BIND:-127.0.0.1}:18081:8081/tcp"],
		"environment": {"API_TOKEN": "${API_TOKEN:?set the token}", "RUST_LOG": "info", "PASSTHROUGH_SECRET": null},
		"network_mode": "service:netns",
		"build": {"context": "./service", "dockerfile": "Dockerfile"},
		"privileged": false,
	},
	"local": {"image": "example-runtime:local", "build": {"context": "."}},
}}

with_service(service) := {"services": {"api": service}}

test_clean_document_is_accepted if {
	count(deny) == 0 with input as good
}

test_host_network_is_refused if {
	count(deny) == 1 with input as with_service({"network_mode": "host"})
}

test_host_pid_is_refused if {
	count(deny) == 1 with input as with_service({"pid": "host"})
}

test_dynamic_namespace_is_refused if {
	count(deny) == 1 with input as with_service({"network_mode": "${MODE:-bridge}"})
}

test_privileged_is_refused if {
	count(deny) == 1 with input as with_service({"privileged": true})
}

test_engine_socket_mount_is_refused if {
	service := {"volumes": [{"type": "bind", "source": "/var/run/docker.sock", "target": "/var/run/docker.sock"}]}
	count(deny) == 1 with input as with_service(service)
}

test_windows_engine_pipe_is_refused if {
	service := {"volumes": [{"type": "npipe", "source": "//./pipe/docker_engine", "target": "/pipe"}]}
	count(deny) == 1 with input as with_service(service)
}

test_engine_socket_behind_a_default_is_refused if {
	service := {"volumes": ["${ENGINE:-/var/run/docker.sock}:/socket"]}
	count(deny) == 1 with input as with_service(service)
}

test_short_build_outside_the_file_is_refused if {
	count(deny) == 1 with input as with_service({"build": "../elsewhere"})
	count(deny) == 0 with input as with_service({"build": "./api"})
}

test_a_file_the_policy_does_not_judge_is_refused if {
	count(deny) == 1 with input as with_service({"extends": {"file": "base.yml", "service": "api"}})
	count(deny) == 0 with input as with_service({"extends": {"file": "../docker-compose.yml", "service": "api"}})
	count(deny) == 1 with input as {"include": ["base.yml"]}
}

test_literal_secret_is_refused if {
	service := {"environment": {"POSTGRES_PASSWORD": "postgres"}}
	count(deny) == 1 with input as with_service(service)
}

test_wildcard_port_is_refused if {
	count(deny) == 1 with input as with_service({"ports": ["5432:5432"]})
}

test_non_loopback_default_is_refused if {
	count(deny) == 1 with input as with_service({"ports": ["${BIND:-0.0.0.0}:5432:5432"]})
}

test_long_syntax_port_is_refused if {
	port := {"target": 5432, "published": "5432", "host_ip": "0.0.0.0"}
	count(deny) == 1 with input as with_service({"ports": [port]})
}

test_mutable_image_is_refused if {
	count(deny) == 1 with input as with_service({"image": "example/application:latest"})
}

test_digest_without_tag_is_refused if {
	service := {"image": concat("", ["example/application", digest])}
	count(deny) == 1 with input as with_service(service)
}

test_unknown_image_variable_is_refused if {
	service := {"image": "${OTHER_IMAGE:?set it}"}
	count(deny) == 1 with input as with_service(service)
}

test_remote_build_context_is_refused if {
	service := {"build": {"context": "https://github.com/example/app.git#main"}}
	count(deny) == 1 with input as with_service(service)
}

test_build_context_above_the_directory_is_refused if {
	count(deny) == 1 with input as with_service({"build": {"context": "../other"}})
}

test_additional_build_contexts_are_refused if {
	service := {"build": {"context": ".", "additional_contexts": {"x": "docker-image://alpine"}}}
	count(deny) == 1 with input as with_service(service)
}

test_interpolated_build_context_is_refused if {
	count(deny) == 1 with input as with_service({"build": {"context": "${CONTEXT:-.}"}})
}

test_backslash_build_context_is_refused if {
	count(deny) == 1 with input as with_service({"build": {"context": "./a\\b"}})
}

test_normalized_loopback_port_is_accepted if {
	port := {"host_ip": "127.0.0.1", "mode": "ingress", "protocol": "tcp", "published": "19080", "target": 8080}
	count(deny) == 0 with input as with_service({"ports": [port]})
}

test_normalized_port_without_host_ip_is_refused if {
	port := {"mode": "ingress", "protocol": "tcp", "published": "5432", "target": 5432}
	count(deny) == 1 with input as with_service({"ports": [port]})
}

test_literal_secret_in_list_form_is_refused if {
	service := {"environment": ["RUST_LOG=info", "POSTGRES_PASSWORD=postgres"]}
	count(deny) == 1 with input as with_service(service)
}

test_list_form_required_and_passthrough_secrets_are_accepted if {
	service := {"environment": ["API_TOKEN=${API_TOKEN:?set it}", "PASSTHROUGH_SECRET", "URL=a=b"]}
	count(deny) == 0 with input as with_service(service)
}
