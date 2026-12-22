use anyhow::Result;

use crate::cli::{Cli, Command, PublishEngine, PublishFormat};
use crate::publish::commands::{OutputFormat, PublishOpts};

pub(super) fn run_publish(cli: &Cli, dry_run: bool) -> Result<()> {
    let Command::Publish(args) = &cli.command else {
        unreachable!("publish adapter called for a non-publish command");
    };
    let opts = PublishOpts {
        keys: args.keys.clone(),
        manifest: args.manifest.clone(),
        dir: args.dir.clone(),
        registry: args.registry.clone(),
        containerfile: args.containerfile.clone(),
        push: args.push,
        no_push: args.no_push,
        force: args.force,
        list: args.list,
        dry_run,
        engine: args.engine.as_ref().map(|e| match e {
            PublishEngine::Buildx => "buildx".into(),
            PublishEngine::Podman => "podman".into(),
        }),
        ci: args.ci.clone(),
        owner: args.owner.clone(),
        repo: args.repo.clone(),
        sha: args.sha.clone(),
        ref_name: args.ref_name.clone(),
        ref_type: args.ref_type.clone(),
        event: args.event.clone(),
        default_branch: args.default_branch.clone(),
        output: match args.output {
            PublishFormat::Text => OutputFormat::Text,
            PublishFormat::Json => OutputFormat::Json,
            PublishFormat::Ndjson => OutputFormat::Ndjson,
        },
    };
    crate::publish::commands::run(&opts)
}
