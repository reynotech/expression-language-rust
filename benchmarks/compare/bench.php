<?php
// Microbenchmark of the real Symfony ExpressionLanguage on the shared expression list.
//
//   SYMFONY_SRC=/path/to/symfony/expression-language /opt/homebrew/bin/php benchmarks/compare/bench.php [out.json]
//
// Same split as the Rust benches:
//   lex_parse   Lexer::tokenize + Parser::parse (no cache)
//   cold        a fresh ExpressionLanguage, then parse
//   cached      ExpressionLanguage::parse on a warm cache
//   node        ParsedExpression::getNodes()->evaluate() on a pre-parsed tree
//   evaluate    ExpressionLanguage::evaluate(string, values) end to end
//
// Symfony's own cache (ArrayAdapter from symfony/cache) is replaced by a minimal
// in-memory PSR-6 pool, because symfony/cache is not part of the checkout. The real
// ArrayAdapter serialises values, so the shim is slightly cheaper on a cold parse; on a
// warm hit neither is reached (ExpressionLanguage keeps its own `parsedExpressions` array).

namespace Psr\Cache {
    interface CacheItemPoolInterface {}
}
namespace Symfony\Contracts\Service {
    interface ResetInterface { public function reset(); }
}
namespace Bench {
    class MemItem {
        public function __construct(private string $key, private mixed $value = null, private bool $hit = false) {}
        public function getKey(): string { return $this->key; }
        public function get(): mixed { return $this->value; }
        public function isHit(): bool { return $this->hit; }
        public function set(mixed $v): static { $this->value = $v; return $this; }
    }
    class MemPool implements \Psr\Cache\CacheItemPoolInterface {
        private array $items = [];
        public function getItem(string $key): MemItem {
            return isset($this->items[$key]) ? new MemItem($key, $this->items[$key], true) : new MemItem($key);
        }
        public function save(MemItem $item): bool { $this->items[$item->getKey()] = $item->get(); return true; }
    }
}
namespace Symfony\Component\Cache\Adapter {
    class ArrayAdapter extends \Bench\MemPool {}
}
namespace {
    use Symfony\Component\ExpressionLanguage\ExpressionLanguage;
    use Symfony\Component\ExpressionLanguage\Lexer;
    use Symfony\Component\ExpressionLanguage\Parser;

    function trigger_deprecation(...$a) {}

    $root = getenv('SYMFONY_SRC');
    if (!$root || !is_file($root.'/ExpressionLanguage.php')) {
        fwrite(STDERR, "Set SYMFONY_SRC to a checkout of symfony/expression-language\n");
        exit(1);
    }
    spl_autoload_register(function ($class) use ($root) {
        $prefix = 'Symfony\\Component\\ExpressionLanguage\\';
        if (str_starts_with($class, $prefix)) {
            $f = $root.'/'.str_replace('\\', '/', substr($class, strlen($prefix))).'.php';
            if (is_file($f)) require $f;
        }
    });

    class BenchEL extends ExpressionLanguage {
        public function fns(): array { return $this->functions; }
    }

    $doc = json_decode(file_get_contents(__DIR__.'/../expressions.json'), true);
    $only = getenv('ONLY') ?: null;

    /** Median ns/op of $fn over several samples, each long enough (~$target ms). */
    function bench(callable $fn, float $targetMs = 60.0, int $samples = 9): float {
        $n = 1;
        while (true) { // calibrate
            $t = hrtime(true);
            for ($i = 0; $i < $n; $i++) $fn();
            $dt = (hrtime(true) - $t) / 1e6;
            if ($dt >= $targetMs / 4) break;
            $n *= 2;
        }
        $n = max(1, (int) ($n * $targetMs / max($dt, 0.001)));
        $res = [];
        for ($s = 0; $s < $samples; $s++) {
            $t = hrtime(true);
            for ($i = 0; $i < $n; $i++) $fn();
            $res[] = (hrtime(true) - $t) / $n;
        }
        sort($res);
        return $res[intdiv($samples, 2)];
    }

    $lexer = new Lexer();
    $out = ['impl' => 'symfony/expression-language', 'php' => PHP_VERSION,
            'opcache' => (bool) ini_get('opcache.enable_cli'), 'jit' => ini_get('opcache.jit') ?: 'off',
            'results' => []];
    $sink = 0;

    foreach ($doc['expressions'] as $c) {
        if ($only && $c['id'] !== $only) continue;
        $expr = $c['expr'];
        $vars = $c['vars'];
        $names = array_keys($vars);

        $el = new BenchEL(new Bench\MemPool());
        $parsed = $el->parse($expr, $names);
        $fns = $el->fns();
        $parser = new Parser($fns);

        $r = [];
        $r['lex'] = bench(function () use ($lexer, $expr, &$sink) { $sink += $lexer->tokenize($expr)->current->cursor ?? 0; });
        $r['lex_parse'] = bench(function () use ($lexer, $parser, $expr, $names, &$sink) {
            $parser->parse($lexer->tokenize($expr), $names); $sink++;
        });
        $r['cold'] = bench(function () use ($expr, $names, &$sink) {
            $e = new ExpressionLanguage(new Bench\MemPool()); $e->parse($expr, $names); $sink++;
        });
        $r['cached'] = bench(function () use ($el, $expr, $names, &$sink) { $el->parse($expr, $names); $sink++; });
        $r['node'] = bench(function () use ($parsed, $fns, $vars, &$sink) { $parsed->getNodes()->evaluate($fns, $vars); $sink++; });
        $r['evaluate'] = bench(function () use ($el, $expr, $vars, &$sink) { $el->evaluate($expr, $vars); $sink++; });
        $out['results'][$c['id']] = array_map(fn($v) => round($v, 1), $r);
        fprintf(STDERR, "%-14s lex_parse %9.0f ns  cached %8.0f  node %8.0f  evaluate %8.0f\n", $c['id'], $r['lex_parse'], $r['cached'], $r['node'], $r['evaluate']);
    }

    $json = json_encode($out, JSON_PRETTY_PRINT);
    if (isset($argv[1])) file_put_contents($argv[1], $json."\n"); else echo $json."\n";
}
