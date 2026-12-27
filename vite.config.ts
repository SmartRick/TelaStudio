import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import path from 'node:path'

const sharedUiRoot = path.resolve(__dirname, '../pixlab-studio-ui')

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: '127.0.0.1',
    fs: {
      allow: [__dirname, sharedUiRoot]
    }
  },
  resolve: {
    alias: {
      '@': path.resolve(__dirname, 'src'),
      '@pixlab-studio': path.resolve(sharedUiRoot, 'src'),
      react: path.resolve(__dirname, 'node_modules/react'),
      'react-dom': path.resolve(__dirname, 'node_modules/react-dom'),
      'radix-ui': path.resolve(__dirname, 'node_modules/radix-ui'),
      sonner: path.resolve(__dirname, 'node_modules/sonner'),
      'lucide-react': path.resolve(__dirname, 'node_modules/lucide-react'),
      '@tabler/icons-react': path.resolve(__dirname, 'node_modules/@tabler/icons-react'),
      clsx: path.resolve(__dirname, 'node_modules/clsx'),
      'tailwind-merge': path.resolve(__dirname, 'node_modules/tailwind-merge'),
      'class-variance-authority': path.resolve(__dirname, 'node_modules/class-variance-authority')
    },
    dedupe: [
      'react',
      'react-dom',
      'radix-ui',
      'sonner',
      'lucide-react',
      '@tabler/icons-react',
      'clsx',
      'tailwind-merge',
      'class-variance-authority'
    ]
  },
  build: {
    target: 'chrome105',
    chunkSizeWarningLimit: 800,
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (
            id.includes('/node_modules/react/') ||
            id.includes('/node_modules/react-dom/') ||
            id.includes('/node_modules/scheduler/') ||
            id.includes('/node_modules/zustand/')
          ) {
            return 'vendor-react'
          }
          if (
            id.includes('/node_modules/radix-ui/') ||
            id.includes('/node_modules/@radix-ui/') ||
            id.includes('/node_modules/sonner/') ||
            id.includes('/node_modules/class-variance-authority/')
          ) {
            return 'vendor-radix'
          }
          if (
            id.includes('/node_modules/lucide-react/') ||
            id.includes('/node_modules/@tabler/icons-react/')
          ) {
            return 'vendor-icons'
          }
          if (id.includes('/node_modules/@tauri-apps/')) {
            return 'vendor-tauri'
          }
          return undefined
        }
      }
    }
  }
})
