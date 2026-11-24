# What GCP needs

gsecret creates nothing in GCP and changes nothing but secret versions. It needs three
things.

## 1. A logged-in gcloud configuration

Each gsecret account points at a gcloud configuration, and every token comes from:

```sh
gcloud auth print-access-token --configuration <cfg>
```

If that command prints a token, gsecret can authenticate. If it does not, run
`gcloud auth login --configuration <cfg>`. The identity is whatever that configuration
is logged in as.

## 2. The Secret Manager API enabled on the project

```sh
gcloud services enable secretmanager.googleapis.com --project <project>
```

A project that already holds secrets has it enabled.

## 3. Permissions on the project

| To | Permission |
|---|---|
| List the secrets (`gsecret list`, the TUI) | `secretmanager.secrets.list` |
| List a secret's versions (`gsecret versions`, `Enter` in the TUI) | `secretmanager.versions.list` |
| Read a value (`gsecret get`, `r`, `v`, `y`, `e`) | `secretmanager.versions.access` |
| Publish a version (`gsecret set`, `e`) | `secretmanager.versions.add` |
| Disable a version (`gsecret set` without `--keep-previous`, `e`, `x`) | `secretmanager.versions.disable` |

Which [predefined roles](https://cloud.google.com/iam/docs/roles-permissions/secretmanager)
grant them:

| Role | list secrets | list versions | access | add | disable |
|---|---|---|---|---|---|
| `roles/secretmanager.admin` | ✓ | ✓ | ✓ | ✓ | ✓ |
| `roles/secretmanager.viewer` | ✓ | ✓ | | | |
| `roles/secretmanager.secretAccessor` | | | ✓ | | |
| `roles/secretmanager.secretVersionManager` | | ✓ | | ✓ | ✓ |
| `roles/secretmanager.secretVersionAdder` | | | | ✓ | |

So, short of `admin`:

| Use | Roles |
|---|---|
| Read only | `viewer` + `secretAccessor` |
| Read and publish | `viewer` + `secretAccessor` + `secretVersionManager` |

`secretVersionAdder` alone is not enough to publish with gsecret: it cannot list or
disable the older versions. With it, `gsecret set --keep-previous` works and a plain
`set` publishes the version and then reports that the others could not be listed.

The roles can also be granted on single secrets. That covers `versions`, `get` and `set`
on those secrets, but listing the secrets, in `gsecret list` and in the TUI, needs
`secretmanager.secrets.list` on the project itself.
