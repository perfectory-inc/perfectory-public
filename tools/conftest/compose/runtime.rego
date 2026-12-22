# Container runtime policy for one Compose file as it is written (lefthook.yml `checks`); the YAML parser resolves
# anchors and merge keys, and a file another one extends or includes is judged by itself.
#
# Prevents: a host-root escape or a moved image. Mounting the engine socket or sharing the host's
# PID/network namespace gives a container root on the host; a published port without a loopback bind serves a dev
# database to the network; a literal secret lands in a public repository; and a tag without a
# digest runs whatever the registry serves next.
package compose

import rego.v1

namespaces := {"network_mode", "ipc", "pid", "uts", "userns_mode"}

secret_key := `(?:^|_)(?:PASSWORD|MASTERKEY|SECRET|TOKEN|KEY)(?:$|_)`

required_env := `^\$\{[A-Z][A-Z0-9_]*:\?[^}]+\}$`

safe_bind := `^(?:127\.0\.0\.1|\$\{[A-Z_][A-Z0-9_]*:-127\.0\.0\.1\}):(?:[0-9]+|\$\{[A-Z_][A-Z0-9_]*:-[0-9]+\}):[0-9]+(?:/(?:tcp|udp))?$`

# Anywhere in a value: `${SOCKET:-/var/run/docker.sock}` mounts it too.
engine_socket := `docker\.sock|docker_engine`

deny contains msg if {
	some name, service in input.services
	some key in namespaces
	mode := service[key]
	contains(sprintf("%v", [mode]), "$")
	msg := sprintf("service %s: %s must be literal, not %v", [name, key, mode])
}

deny contains msg if {
	some name, service in input.services
	some key in namespaces
	service[key] == "host"
	msg := sprintf("service %s: %s: host shares the host's namespace", [name, key])
}

deny contains msg if {
	some name, service in input.services
	object.get(service, "privileged", false) != false
	msg := sprintf("service %s: privileged services are forbidden", [name])
}

deny contains msg if {
	some name, service in input.services
	walk(service, [_, value])
	is_string(value)
	regex.match(engine_socket, value)
	msg := sprintf("service %s: mounting a container-engine control socket is forbidden (%s)", [name, value])
}

deny contains msg if {
	some name, service in input.services
	some key, value in environment(object.get(service, "environment", {}))
	regex.match(secret_key, key)
	value != null
	not regex.match(required_env, value)
	msg := sprintf("service %s: secret-like environment %s requires ${NAME:?message}, not a value", [name, key])
}

# Compose keeps the form it was written in: a mapping, or a list of `KEY=value` / bare `KEY`.
environment(env) := env if is_object(env)

environment(env) := {key: value |
	some entry in env
	parts := split(entry, "=")
	key := parts[0]
	value := entry_value(entry, parts)
} if is_array(env)

entry_value(entry, parts) := null if count(parts) == 1

entry_value(entry, parts) := substring(entry, count(parts[0]) + 1, -1) if count(parts) > 1

deny contains msg if {
	some name, service in input.services
	some port in object.get(service, "ports", [])
	not loopback(port)
	msg := sprintf("service %s: published port %v must bind 127.0.0.1 (literal, or ${NAME:-127.0.0.1})", [name, port])
}

loopback(port) if {
	is_string(port)
	regex.match(safe_bind, port)
}

# The long form.
loopback(port) if {
	is_object(port)
	port.host_ip == "127.0.0.1"
}

# A file named otherwise is not judged (lefthook.yml picks `*compose*`), so none is pulled in from here.
deny contains msg if {
	some name, service in input.services
	file := object.get(service, ["extends", "file"], "compose.yml")
	not regex.match(`^[^$]*compose[^/$]*\.ya?ml$`, file)
	msg := sprintf("service %s: extends %s, which the Compose policy does not judge; name it *compose*.yml", [name, file])
}

deny contains msg if {
	input.include
	msg := "include is unsupported; the Compose policy judges one file at a time"
}

deny contains msg if {
	some name, service in input.services
	image := service.image
	not image_is_immutable(image)
	msg := sprintf("service %s: image %s needs tag@sha256 (only *:local may omit a digest)", [name, image])
}

image_is_immutable(reference) if {
	endswith(reference, ":local")
	not contains(reference, "@")
	not regex.match(`\s`, reference)
}

image_is_immutable(reference) if {
	parts := split(reference, "@sha256:")
	count(parts) == 2
	regex.match(`^[0-9a-f]{64}$`, parts[1])
	regex.match(`^[^\s${}]+:[^\s/:${}]+$`, parts[0])
}

deny contains msg if {
	some name, service in input.services
	context := build_context(service.build)
	not local_context(context)
	msg := sprintf("service %s: build context %v must be . or a literal ./ path below the Compose file", [name, context])
}

deny contains msg if {
	some name, service in input.services
	some key in {"additional_contexts", "dockerfile_inline"}
	service.build[key]
	msg := sprintf("service %s: build %s is unsupported (it reads outside the declared context)", [name, key])
}

# The short form is the context itself.
build_context(build) := build if is_string(build)

build_context(build) := object.get(build, "context", null) if is_object(build)

local_context(".")

local_context(context) if {
	is_string(context)
	startswith(context, "./")
	not regex.match(`[$\\{}]|(^|/)\.\.(/|$)`, context)
}
