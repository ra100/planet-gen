// wgpu only calls createRenderPipeline, which stalls Chrome's GPU process until
// the driver has compiled the shader, and Chrome ends that process after about
// 30 seconds. Between begin() and end() the call returns a stand-in at once and
// compiles through createRenderPipelineAsync; setPipeline then replaces the
// stand-in by the real pipeline. Stand-ins have no other use: the pipelines
// built this way have an explicit layout, so wgpu never asks them for one.

const builds = [];
const pipelines = new WeakMap();
let current = null;
let installed = false;

function install() {
  const device = GPUDevice.prototype;
  const create = device.createRenderPipeline;
  device.createRenderPipeline = function (descriptor) {
    if (current === null) {
      return create.call(this, descriptor);
    }
    const build = current;
    const standIn = { label: descriptor.label ?? "" };
    this.createRenderPipelineAsync(descriptor).then(
      (pipeline) => {
        pipelines.set(standIn, pipeline);
        build.ready = true;
      },
      (error) => {
        build.failure = String(error?.message ?? error);
      },
    );
    return standIn;
  };
  const pass = GPURenderPassEncoder.prototype;
  const setPipeline = pass.setPipeline;
  pass.setPipeline = function (pipeline) {
    setPipeline.call(this, pipelines.get(pipeline) ?? pipeline);
  };
  installed = true;
}

export function begin() {
  if (!installed) {
    install();
  }
  current = { ready: false, failure: undefined };
  return builds.push(current) - 1;
}

export function end() {
  current = null;
}

export function isReady(ticket) {
  return builds[ticket].ready;
}

export function failure(ticket) {
  return builds[ticket].failure;
}
