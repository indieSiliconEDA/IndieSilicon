# syntax=docker/dockerfile:1.14
#
# IndieSilicon engine image: every Linux-side EDA tool in one pinned image (ADR-012).
#
# Strategy: take the tools from a pinned IIC-OSIC-TOOLS release (Apache-2.0, built from pinned
# source commits), add what it lacks (bitwuzla, boolector, z3, slang-server), remove what we do
# not ship (PDKs per ADR-010, desktop-only and unrelated tool trees), flatten to one layer, and
# put each tool on a bare PATH through small launchers. Nothing is compiled here except
# boolector (a few minutes).
#
# Build:  docker build -t indiesilicon/engine:dev engine/
# Run:    docker run --rm -v "$PWD":/work -w /work indiesilicon/engine:dev yosys -V
# There is deliberately no ENTRYPOINT: the docker backend (indie-exec) runs the tool as the
# container command.

ARG IIC_IMAGE=hpretl/iic-osic-tools@sha256:bc8a36ad88a3c9a8edf24cb4fa97141aaa570e1243be50b28eb90f980498e380

#######################################################################
# Upstream tool image (tag 2026.11, pinned by digest)
#######################################################################
FROM ${IIC_IMAGE} AS iic

#######################################################################
# Extra solvers and language server, installed under /opt/indie/solvers
#######################################################################
FROM iic AS extras
USER root
SHELL ["/bin/bash", "-euo", "pipefail", "-c"]
ENV DEBIAN_FRONTEND=noninteractive
WORKDIR /tmp/extras

# Versions and checksums are mirrored in versions.lock.
ARG BITWUZLA_VERSION=0.11.0
ARG BITWUZLA_SHA256=628e69704085719ddfd5b73bb00910283cedc6dcc1e6581ec148e781bd562414
ARG Z3_VERSION=5.4.1
ARG Z3_SHA256=b548bac48ef2452b4e09ea2945cf4b011d5f43fcf39e4799df268ee7e0769d85
ARG SLANG_SERVER_VERSION=0.3.1
ARG SLANG_SERVER_SHA256=5162701e675e5b2cc8b43eab1b98a2af8bc2081667fc80d07aa971866bc9b867
ARG BOOLECTOR_VERSION=3.2.4
ARG BOOLECTOR_COMMIT=393cdfba3735d334bb4e6525500b8a0280dd41e6

RUN mkdir -p /opt/indie/solvers/bin /opt/indie/solvers/lib

# bitwuzla: official static build.
RUN curl -fsSL -o bitwuzla.zip \
      "https://github.com/Bitwuzla/bitwuzla/releases/download/${BITWUZLA_VERSION}/Bitwuzla-Linux-x86_64-static.zip" \
 && echo "${BITWUZLA_SHA256}  bitwuzla.zip" | sha256sum -c - \
 && python3 -I -c "import zipfile,sys; zipfile.ZipFile('bitwuzla.zip').extractall('bw')" \
 && install -m 0755 "bw/Bitwuzla-Linux-x86_64-static/bin/bitwuzla" /opt/indie/solvers/bin/bitwuzla

# z3: official release (binary plus its shared library).
RUN curl -fsSL -o z3.zip \
      "https://github.com/Z3Prover/z3/releases/download/z3-${Z3_VERSION}/z3-${Z3_VERSION}-x64-glibc-2.39.zip" \
 && echo "${Z3_SHA256}  z3.zip" | sha256sum -c - \
 && python3 -I -c "import zipfile; zipfile.ZipFile('z3.zip').extractall('z3')" \
 && install -m 0755 "z3/z3-${Z3_VERSION}-x64-glibc-2.39/bin/z3" /opt/indie/solvers/bin/z3 \
 && { ldd /opt/indie/solvers/bin/z3 | grep -q "libz3.so => not found" \
      && install -m 0755 "z3/z3-${Z3_VERSION}-x64-glibc-2.39/bin/libz3.so" /opt/indie/solvers/lib/libz3.so; true; }

# slang-server: official release binary.
RUN curl -fsSL -o ss.tgz \
      "https://github.com/hudson-trading/slang-server/releases/download/v${SLANG_SERVER_VERSION}/slang-server-linux-x64.tar.gz" \
 && echo "${SLANG_SERVER_SHA256}  ss.tgz" | sha256sum -c - \
 && mkdir ss && tar -xzf ss.tgz -C ss \
 && install -m 0755 ss/slang-server /opt/indie/solvers/bin/slang-server

# boolector: no binary releases, so build the pinned commit (cadical + btor2tools from contrib).
RUN git clone --filter=blob:none https://github.com/Boolector/boolector.git \
 && cd boolector \
 && git checkout "${BOOLECTOR_COMMIT}" \
 && ./contrib/setup-cadical.sh \
 && ./contrib/setup-btor2tools.sh \
 && ./configure.sh --prefix /opt/indie/solvers \
 && make -C build -j"$(nproc)" install \
 && /opt/indie/solvers/bin/boolector --version

#######################################################################
# Trim and finish
#######################################################################
FROM iic AS slim
USER root
SHELL ["/bin/bash", "-euo", "pipefail", "-c"]
ARG TOOLS=/foss/tools

COPY --from=extras /opt/indie/solvers /opt/indie/solvers
COPY env.sh install-wrappers.sh check-versions.sh check_versions.py versions.lock wsl.conf /opt/indie/
COPY smoke/ /opt/indie/smoke/
# KLayout macros for scripts run inside the container (8A). Only the two .py files.
COPY klayout/ /opt/indie/klayout/

# ADR-010: no PDKs in the image. /pdks is an empty mount point for the runtime install.
# The rest are tool trees the engine does not use (analog RF/EM, RISC-V, schematic GUIs, ...).
# The list is deliberately conservative: LibreLane, ciel and cocotb pull in many Python
# packages, so Python site-packages stay untouched.
RUN cd / \
 && rm -rf /foss/pdks /foss/examples /foss/designs \
 && mkdir -p /pdks /foss/designs \
 && for t in openems palace xyce riscv-gnu-toolchain spike pulp kactus2 qucs-s gds3d rftoolkit \
             pyopus vacask xcircuit irsim qflow gaw3-xschem xschem cvc_rv door; do \
      rm -rf "${TOOLS:?}/$t"; \
    done \
 && find "${TOOLS}/bin" -xtype l -delete \
 && chmod +x /opt/indie/*.sh /opt/indie/smoke/run.sh \
 && ln -s /opt/indie/check-versions.sh /usr/local/bin/check-versions.sh \
 && TOOLS="${TOOLS}" /opt/indie/install-wrappers.sh \
 && cp /opt/indie/wsl.conf /etc/wsl.conf \
 && (getent passwd indie > /dev/null || { \
       u="$(getent passwd 1000 | cut -d: -f1 || true)"; \
       if [ -n "$u" ]; then usermod -l indie -d /home/indie -m "$u" 2> /dev/null || usermod -l indie "$u"; groupmod -n indie "$(getent group 1000 | cut -d: -f1)" 2> /dev/null || true; \
       else useradd -m -u 1000 -s /bin/bash indie; fi; }) \
 && mkdir -p /home/indie && chown 1000:1000 /home/indie /pdks \
 && rm -rf /tmp/* /var/lib/apt/lists/* /root/.cache

#######################################################################
# Final image: one flat layer, explicit environment, no ENTRYPOINT
#######################################################################
FROM scratch AS engine
COPY --from=slim / /

ENV LANG=en_US.UTF-8 \
    LC_ALL=en_US.UTF-8 \
    TOOLS=/foss/tools \
    HOME=/home/indie \
    PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

LABEL org.opencontainers.image.title="IndieSilicon engine" \
      org.opencontainers.image.description="Linux-side EDA tools for IndieSilicon Studio (yosys, verilator, openroad, librelane, klayout, magic, netgen, ngspice, ...)" \
      org.opencontainers.image.source="https://github.com/indiesilicon/indiesilicon" \
      org.opencontainers.image.licenses="Apache-2.0 AND GPL-3.0-or-later AND LGPL-3.0-or-later AND MIT AND BSD-3-Clause (per tool; see /opt/indie/versions.lock)" \
      org.opencontainers.image.base.name="hpretl/iic-osic-tools:2026.11"

USER 1000:1000
WORKDIR /work
CMD ["bash"]
