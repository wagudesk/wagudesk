import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';

// SvelteKit 3 : plus de svelte.config.js, tout passe par le plugin.
export default {
  plugins: [sveltekit({ adapter: adapter({ fallback: 'index.html' }) })]
};
