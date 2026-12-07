FROM node:24.18.0@sha256:5711a0d445a1af54af9589066c646df387d1831a608226f4cd694fc59e745059

# Ruff lints the tracked Python outside scripts/vendor/ (make lint-python, run by make lint-container). The release binary is
# pinned by version and by the SHA-256 of each architecture's archive; any other architecture fails.
ARG RUFF_VERSION=0.17.6
ARG RUFF_SHA256_AMD64=94b33791f48cd54ab35ad673a443a5c001d3e6d87effeaba9899070b700d45f3
ARG RUFF_SHA256_ARM64=d4eea36ee6228f6c6bbcf0aea4ebf66fe0e595eedc6cffe628d7b8ba3623390f

# Toolchain only: no source, test output, host Git metadata, or package caches.
# PyYAML parses GitHub workflow job and step fields with source locations for test/workflow-pins.py.
RUN apt-get update \
    && apt-get install -y --no-install-recommends bash git make python3-jsonschema python3-yaml shellcheck shfmt time \
    && rm -rf /var/lib/apt/lists/* \
    && printf 'git-locks isolated test runtime v1\n' > /opt/git-locks-test-runtime
RUN set -eu; \
    case "$(dpkg --print-architecture)" in \
      amd64) triple=x86_64-unknown-linux-gnu; sum="${RUFF_SHA256_AMD64}" ;; \
      arm64) triple=aarch64-unknown-linux-gnu; sum="${RUFF_SHA256_ARM64}" ;; \
      *) echo "ruff: no pinned archive for $(dpkg --print-architecture)" >&2; exit 1 ;; \
    esac; \
    curl -fsSL --proto '=https' -o /tmp/ruff.tar.gz \
      "https://github.com/astral-sh/ruff/releases/download/${RUFF_VERSION}/ruff-${triple}.tar.gz"; \
    printf '%s  /tmp/ruff.tar.gz\n' "${sum}" | sha256sum -c -; \
    tar -xzf /tmp/ruff.tar.gz -C /usr/local/bin --strip-components=1 "ruff-${triple}/ruff"; \
    rm /tmp/ruff.tar.gz; \
    test "$(ruff --version)" = "ruff ${RUFF_VERSION}"
RUN curl -fsSL --proto '=https' -o /tmp/cosign \
      https://github.com/sigstore/cosign/releases/download/v3.1.6/cosign-linux-amd64 \
    && printf '%s  /tmp/cosign\n' 318a99ade4156a0c4113aa983b46c0a0830fa7896a096c63121ee47b610a94c6 | sha256sum -c - \
    && install -m 0755 /tmp/cosign /usr/local/bin/cosign \
    && rm /tmp/cosign
USER node
WORKDIR /work
ENV HOME=/home/node PYTHONDONTWRITEBYTECODE=1 GIT_CONFIG_NOSYSTEM=1
CMD ["sleep", "infinity"]
