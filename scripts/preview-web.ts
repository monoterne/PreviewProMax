if (!await Bun.file('dist/index.html').exists()) {
  throw new Error('Run bun run build:web before serving the web build.');
}

const files = new Bun.Glob('**/*').scanSync('dist');
const routes = Object.fromEntries(Array.from(files, file => [
  `/${file.replaceAll('\\', '/')}`, () => new Response(Bun.file(`dist/${file}`)),
]));
routes['/'] = routes['/index.html'];

const server = Bun.serve({ hostname: '127.0.0.1', port: 4174, routes });
console.log(`Web preview listening at ${server.url}`);
