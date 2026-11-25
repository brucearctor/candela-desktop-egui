//! Generates protobuf message types from the vendored `.proto` files.
//!
//! Messages only: the Connect transport in `services::rpc` is written by hand on
//! purpose. Generated stubs would pull in an async runtime this app does not
//! have, while unary Connect is a POST with a body.
//!
//! The protos are vendored from `buf.build/candelahq/protos` so the build is
//! offline and the wire shape cannot drift without a diff.

fn main() {
    println!("cargo:rerun-if-changed=proto");

    let files = [
        "proto/candela/types/common.proto",
        "proto/candela/types/model_catalog.proto",
        "proto/candela/types/trace.proto",
        "proto/candela/types/user.proto",
        "proto/candela/types/project.proto",
        "proto/candela/types/annotation.proto",
        "proto/candela/v1/dashboard_service.proto",
        "proto/candela/v1/model_catalog_service.proto",
        "proto/candela/v1/trace_service.proto",
        "proto/candela/v1/user_service.proto",
        "proto/candela/v1/project_service.proto",
        "proto/candela/v1/annotation_service.proto",
    ];

    buffa_build::Config::new()
        .files(&files)
        .includes(&["proto"])
        .include_file("candela_protos.rs")
        .compile()
        .expect("protobuf generation");
}
