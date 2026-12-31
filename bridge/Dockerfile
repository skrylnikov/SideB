FROM rust:1.95-slim-bookworm AS build
WORKDIR /work/SideB
COPY --from=mesh Cargo.toml /work/SiftMesh/
COPY --from=mesh src /work/SiftMesh/src
COPY plugins/sdk plugins/sdk
COPY plugins/musicbrainz plugins/musicbrainz
COPY plugins/catalogs plugins/catalogs
COPY bridge/Cargo.toml bridge/Cargo.lock bridge/
COPY bridge/src bridge/src
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/work/SideB/bridge/target \
    find bridge/src plugins /work/SiftMesh/src -type f -exec touch {} + && \
    CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked --manifest-path bridge/Cargo.toml -j 3 && cp bridge/target/debug/siftmesh-bridge /bridge

FROM debian:bookworm-slim
COPY --from=build /bridge /usr/local/bin/siftmesh-bridge
USER 65532:65532
ENTRYPOINT ["siftmesh-bridge"]
CMD ["/data/bridge.key"]
