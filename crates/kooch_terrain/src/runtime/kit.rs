//! The terrain's compiled code (#2224), apart from the runtime's buffers: a scene change gives the
//! memory back and compiles nothing again. What is missing compiles off the main thread.

use std::sync::Arc;
use std::thread::JoinHandle;

use rayon::prelude::*;

use super::field_fill::FieldFill;
use super::passes::{Pass, compile};
use super::record::sorted;
use super::run::Source;
use super::shaders::MODULES;
use crate::{BARE_SPHERE, BlockAtlas, DEFAULT_CAPACITY};

/// Threads that compile. Their own pool: physics waits on the shared one inside a frame.
const THREADS: usize = 4;

pub(crate) struct Kit {
    pub cache: Option<wgpu::PipelineCache>,
    /// Count and write.
    pub mesh: [Pass; 2],
    pub passes: Vec<Pass>,
    /// `None` where it does not compile; the GI's rays then read the sky past the screen.
    pub fill: Option<FieldFill>,
    /// The first is the bare sphere and always stays.
    pub sources: Vec<Source>,
    /// Generators of the last build that do not compile, so they are not tried every frame.
    refused: Vec<Arc<str>>,
}

/// The parts no generator changes.
enum Part {
    Mesh(&'static str, String, &'static [&'static str]),
    Module(usize),
}

impl Kit {
    /// `kept` with every generator of `wanted`; without `kept`, all of it.
    pub fn build(
        device: &wgpu::Device,
        cache: Option<&wgpu::PipelineCache>,
        kept: Option<Self>,
        wanted: &[Arc<str>],
    ) -> Result<Self, String> {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(THREADS)
            .build()
            .map_err(|e| format!("no threads to compile on: {e}"))?;
        let tiles = BlockAtlas::tiles_at(device, DEFAULT_CAPACITY);
        let mut missing: Vec<Arc<str>> = Vec::new();
        for source in wanted {
            let known = kept.as_ref().is_some_and(|kit| kit.has(source));
            if !known && !missing.contains(source) {
                missing.push(Arc::clone(source));
            }
        }
        let (kit, made) = pool.install(|| {
            rayon::join(
                || kept.map_or_else(|| Self::fixed(device, cache), Ok),
                || {
                    missing
                        .par_iter()
                        .map(|wgsl| Source::new(device, cache, wgsl, tiles))
                        .collect::<Vec<_>>()
                },
            )
        });
        let mut kit = kit?;
        kit.refused.clear();
        for (wgsl, made) in missing.into_iter().zip(made) {
            match made {
                Ok(source) => kit.sources.push(source),
                Err(_) => kit.refused.push(wgsl),
            }
        }
        Ok(kit)
    }

    fn fixed(device: &wgpu::Device, cache: Option<&wgpu::PipelineCache>) -> Result<Self, String> {
        let shared = device.limits().max_compute_workgroup_storage_size;
        if shared < crate::mesh::WRITE_SHARED_BYTES {
            return Err(format!(
                "planet meshing needs {} bytes of workgroup memory, the device gives {shared}",
                crate::mesh::WRITE_SHARED_BYTES
            ));
        }
        let tiles = BlockAtlas::tiles_at(device, DEFAULT_CAPACITY);
        let constants = [
            ("TILES_X", f64::from(tiles.x)),
            ("TILES_Y", f64::from(tiles.y)),
        ];
        let [count, write] = crate::mesh::sources();
        let mut parts = vec![
            Part::Mesh("terrain_count", count, &["count_main"]),
            Part::Mesh("terrain_write", write, &["write_main"]),
        ];
        parts.extend((0..MODULES.len()).map(Part::Module));
        let ((made, bare), fill) = rayon::join(
            || {
                rayon::join(
                    || {
                        parts
                            .par_iter()
                            .map(|part| match part {
                                Part::Mesh(label, source, entries) => {
                                    compile(device, cache, label, source, entries, &constants)
                                }
                                Part::Module(at) => {
                                    let module = MODULES[*at];
                                    let source = module.source();
                                    compile(
                                        device,
                                        cache,
                                        module.name,
                                        &source,
                                        module.entries,
                                        &[],
                                    )
                                }
                            })
                            .collect::<Result<Vec<_>, _>>()
                    },
                    || Source::new(device, cache, BARE_SPHERE, tiles),
                )
            },
            || FieldFill::new(device, cache),
        );
        let mut made = made?.into_iter().flatten();
        let (Some(count), Some(write)) = (made.next(), made.next()) else {
            return Err("a mesh pass compiled empty".to_owned());
        };
        Ok(Self {
            cache: cache.cloned(),
            mesh: [count, write],
            passes: sorted(made.collect())?,
            fill: fill
                .inspect_err(|why| {
                    tracing::error!(target: "kooch_terrain", "gi field unavailable:\n{why}");
                })
                .ok(),
            sources: vec![bare?],
            refused: Vec::new(),
        })
    }

    /// A stopped runtime's code; the field's fill stays with the terrain.
    pub fn of(
        cache: Option<wgpu::PipelineCache>,
        mesh: [Pass; 2],
        passes: Vec<Pass>,
        sources: Vec<Source>,
    ) -> Self {
        Self {
            cache,
            mesh,
            passes,
            fill: None,
            sources,
            refused: Vec::new(),
        }
    }

    fn has(&self, wgsl: &str) -> bool {
        self.sources.iter().any(|source| source.wgsl == wgsl)
            || self.refused.iter().any(|refused| **refused == *wgsl)
    }
}

/// The compiled code while no runtime holds it.
#[derive(Default)]
pub(crate) enum Code {
    #[default]
    Absent,
    Making(JoinHandle<Result<Kit, String>>),
    Ready(Box<Kit>),
}

impl Code {
    pub fn is_making(&self) -> bool {
        matches!(self, Self::Making(_))
    }

    /// The code once it holds every generator of `wanted`, `None` while a thread compiles it.
    pub fn take(
        &mut self,
        device: &wgpu::Device,
        cache: Option<&wgpu::PipelineCache>,
        wanted: Vec<Arc<str>>,
    ) -> Option<Result<Kit, String>> {
        let kept = match std::mem::take(self) {
            Self::Absent => None,
            Self::Ready(kit) => Some(*kit),
            Self::Making(thread) if !thread.is_finished() => {
                *self = Self::Making(thread);
                return None;
            }
            Self::Making(thread) => match thread.join() {
                Ok(Ok(kit)) => Some(kit),
                Ok(Err(why)) => return Some(Err(why)),
                Err(_) => return Some(Err("compiling panicked".to_owned())),
            },
        };
        let kept = match kept {
            Some(kit) if wanted.iter().all(|source| kit.has(source)) => return Some(Ok(kit)),
            kept => kept,
        };
        let (device, cache) = (device.clone(), cache.cloned());
        let thread = std::thread::Builder::new()
            .name("terrain shaders".to_owned())
            .spawn(move || Kit::build(&device, cache.as_ref(), kept, &wanted));
        match thread {
            Ok(thread) => {
                *self = Self::Making(thread);
                None
            }
            Err(why) => Some(Err(format!("no thread to compile on: {why}"))),
        }
    }
}
