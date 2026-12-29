import typescript from '@rollup/plugin-typescript';

export default [
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/dom/hydration.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/hydration.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/dom/dom_wire.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/dom_wire.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/dom/namespaces.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/namespaces.test.js',
                format: 'cjs',
                // The chunks `DriverDom` loads, in the same file
                inlineDynamicImports: true,
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/dom/injects.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/injects.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/dom/map_nodes.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/map_nodes.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/canvas.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/canvas.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/canvas_lazy.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/canvas_lazy.test.js',
                format: 'cjs',
                // The chunk it loads, in the same file
                inlineDynamicImports: true,
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/webgl.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/webgl.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/audio.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/audio.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/audio_lazy.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/audio_lazy.test.js',
                format: 'cjs',
                // The chunk it loads, in the same file
                inlineDynamicImports: true,
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/gpu_lazy.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/gpu_lazy.test.js',
                format: 'cjs',
                // The chunk it loads, in the same file
                inlineDynamicImports: true,
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/webgpu.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/webgpu.test.js',
                format: 'cjs',
                // The chunk it loads, in the same file
                inlineDynamicImports: true,
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/languages.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/languages.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/localStorage.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/localStorage.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/interval.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/interval.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/files.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/files.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/focusReturn.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/focusReturn.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/animationFrames.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/animationFrames.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/dom/callbackManager.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/callbackManager.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/fetchExec.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/fetchExec.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/location/browserLocation.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/browserLocation.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/websocket/connection.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/connection.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/websocket/websocket.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/websocket.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/image.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/image.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/image_origin.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/image_origin.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/api/command/image_lazy.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/image_lazy.test.js',
                format: 'cjs',
                // The chunk it loads, in the same file
                inlineDynamicImports: true,
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/boot.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/boot.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    },
    {
        input: 'crates/vertigo/src/driver_module/src_js/jsjson.test.ts',
        output: [
            {
                sourcemap: true,
                file: 'build/jsjson.test.js',
                format: 'cjs',
            }
        ],
        plugins: [
            typescript({
                sourceMap: true,
                inlineSources: true,
            }),
        ],
    }
];
