"""Fixed synthetic SearXNG responses for the offline performance harness.

Every payload here is a literal table of rows: the fake server in fake_searx.py replays
exactly these documents and nothing is generated, shuffled or timed at request time. The rows
are shaped like a real SearXNG answer (engines, non-ASCII titles and snippets, long snippets,
locale and version clones, bare roots) so ranking and rendering do the work they do live,
without a live query.

Keyed by the exact `q=` value wsc sends. A miss is answered with an empty result list and is
logged by the server, so a changed query spelling shows up in the request log instead of
silently measuring different data.
"""


def _row(title, url, snippet, engines):
    return {
        "url": url,
        "title": title,
        "content": snippet,
        "engine": engines[0],
        "engines": list(engines),
        "positions": [1],
        "score": 1.0,
        "category": "general",
        "template": "default.html",
    }


def _payload(query, rows, dead=None):
    return {
        "query": query,
        "number_of_results": len(rows),
        "results": [_row(*r) for r in rows],
        "answers": [],
        "corrections": [],
        "infoboxes": [],
        "suggestions": [],
        "unresponsive_engines": list(dead or []),
    }


# --------------------------------------------------------------------- keyword

DJANGO_ROWS = [
    (
        "Migrations | Django documentation",
        "https://docs.djangoproject.com/en/6.1/topics/migrations/",
        "Migrations are Django's way of propagating changes you make to your models into the "
        "database schema. Squashing migrations lets you reduce the number of files before a "
        "deploy, which keeps startup cheap on a large project.",
        ["google", "brave"],
    ),
    (
        "Migrations | Django documentation",
        "https://docs.djangoproject.com/en/5.2/topics/migrations/",
        "Migrations are Django's way of propagating changes you make to your models into the "
        "database schema.",
        ["bing"],
    ),
    (
        "Migrations | Django documentation",
        "https://docs.djangoproject.com/fr/6.1/topics/migrations/",
        "Les migrations sont la façon dont Django propage les modifications de vos modèles.",
        ["qwant"],
    ),
    (
        "How to squash django migrations - Stack Overflow",
        "https://stackoverflow.com/questions/29555082/how-to-squash-django-migrations",
        "Run makemigrations --squash and then keep the squashed file. The tricky part is a "
        "dependency that still points at a replaced migration, which is why you delete the old "
        "ones and renumber the replacement.",
        ["google", "duckduckgo", "brave"],
    ),
    (
        "django/django: The Web framework for perfectionists with deadlines",
        "https://github.com/django/django",
        "Django is a high-level Python web framework that encourages rapid development and a "
        "clean, pragmatic design. The migration machinery lives in django/db/migrations.",
        ["github", "google"],
    ),
    (
        "Squashing migrations - Django documentation",
        "https://docs.djangoproject.com/en/dev/topics/migrations/#squashing-migrations",
        "Squashing takes the migrations you have and combines them into one or a few files that "
        "still represent the same changes, without depending on the old files.",
        ["brave", "mojeek"],
    ),
    (
        "Django Migrations: A Primer",
        "https://realpython.com/django-migrations-a-primer/",
        "A migration is a Python file that describes one change to your database schema. Django "
        "generates them from your models, and squashmigrations is the command that folds a long "
        "history into a shorter one.",
        ["duckduckgo"],
    ),
    (
        "Understanding Django migration squashing",
        "https://medium.com/@dev/understanding-django-migration-squashing-9f1c2",
        "Squashing is not just tidying. On a project with four hundred migration files, each "
        "deploy walks the whole graph, and folding it to a dozen files can save seconds of "
        "startup every time a worker boots.",
        ["google"],
    ),
    (
        "django-admin and manage.py: squashmigrations",
        "https://docs.djangoproject.com/en/6.1/ref/django-admin/#squashmigrations",
        "squashmigrations app_label [start_migration_name] migration_name folds the migrations "
        "of one app into fewer files. Options: --no-optimize and --squashed-name.",
        ["mojeek"],
    ),
    (
        "Django マイグレーションの圧縮",
        "https://zenn.dev/example/articles/django-migration-squash",
        "マイグレーションを圧縮すると、デプロイ時の起動時間が短くなります。django の "
        "squashmigrations コマンドは、複数のファイルを一つにまとめます。",
        ["google", "bing"],
    ),
    (
        "Django göçlerini sıkıştırma",
        "https://example.com.tr/blog/django-goc-sikistirma",
        "Django projelerinde göç dosyaları birikince sıkıştırma gerekir. squashmigrations "
        "komutu eski dosyaları tek bir dosyada birleştirir.",
        ["bing"],
    ),
    (
        "Search results for django migrations squash",
        "https://example-search.example/results?q=django+migrations+squash",
        "Every search engine result page that echoes the query back, which is not an answer.",
        ["mojeek"],
    ),
    (
        "Django migrations squash crossword clue",
        "https://www.wordplays.example/crossword/django-migrations-squash",
        "A thesaurus page wearing the query as a title.",
        ["mojeek"],
    ),
    (
        "Django",
        "https://www.djangoproject.com/",
        "The web framework for perfectionists with deadlines.",
        ["google", "bing", "brave"],
    ),
    (
        "Django migrations: what the files actually do",
        "https://blog.example.dev/django-migrations-what-the-files-do",
        "Each migration is a small program: operations in order, dependencies on other "
        "migrations, and an atomic flag. Squashing compiles that program into a shorter one.",
        ["brave"],
    ),
    (
        "Squash or fold: migration strategies compared",
        "https://engineering.example.io/squash-or-fold",
        "Two strategies for a long migration history: squash periodically, or start a fresh "
        "initial migration and mark the old ones as replaced.",
        ["duckduckgo", "google"],
    ),
    (
        "django-migrations-squash cheatsheet",
        "https://gist.github.com/example/8f2c1",
        "python manage.py squashmigrations myapp 0001 0042; then remove the replaced files and "
        "fix any dependency that named them.",
        ["github"],
    ),
    (
        "Why my django migrations kept reapplying",
        "https://reddit.com/r/django/comments/example/why_migrations_reapplied",
        "The squashed file had a dependency on a migration I had deleted, so the recorder could "
        "not place it and re-ran the whole chain.",
        ["reddit"],
    ),
    (
        "Django migration squashing in a monorepo",
        "https://news.ycombinator.com/item?id=39281",
        "Six services, one database, and a squash window that has to land between two deploys.",
        ["hn"],
    ),
    (
        "Django 5.2 release notes",
        "https://docs.djangoproject.com/en/6.1/releases/5.2/",
        "Migration autodetector changes and the new --squashed-name option.",
        ["google"],
    ),
    (
        "Как сжать миграции Django",
        "https://habr.com/ru/articles/example/",
        "squashmigrations объединяет миграции Django в один файл, чтобы ускорить развёртывание.",
        ["yandex"],
    ),
    (
        "django-migrations-squash",
        "https://pypi.org/project/django-migrations-squash/",
        "A small helper that lists the migrations a squash would replace.",
        ["pypi"],
    ),
    (
        "Django migrations squash: five mistakes",
        "https://dev.to/example/django-migrations-squash-five-mistakes",
        "Squashing before a release, deleting the replaced files too early, and forgetting the "
        "dependency rewrite are the three that break a deploy.",
        ["devto", "google"],
    ),
    (
        "Django migration operations reference",
        "https://docs.djangoproject.com/en/6.1/ref/migration-operations/",
        "The operations a migration file may carry, and what each one compiles to.",
        ["bing", "brave"],
    ),
]

# ---------------------------------------------------------------- question

LAMBDA_ROWS = [
    (
        "Provisioned Concurrency - AWS Lambda",
        "https://docs.aws.amazon.com/lambda/latest/dg/provisioned-concurrency.html",
        "Provisioned Concurrency keeps a pool of initialized execution environments ready to "
        "respond in double-digit milliseconds. It removes the cold start from the request path "
        "for the versions and aliases you allocate it to, and you pay for the concurrency while "
        "it is allocated, whether or not it serves a request.",
        ["google", "brave"],
    ),
    (
        "Managing Lambda cold starts with provisioned concurrency",
        "https://aws.amazon.com/blogs/compute/managing-lambda-cold-starts-with-provisioned-concurrency/",
        "A cold start happens when a request lands on an environment that has no initialized "
        "runtime. Provisioned concurrency pre-initializes environments, so the first request "
        "after a deploy does not pay for the runtime boot.",
        ["google", "bing"],
    ),
    (
        "What is AWS Lambda provisioned concurrency?",
        "https://www.serverless.com/blog/provisioned-concurrency",
        "Provisioned concurrency is the number of execution environments kept warm for a "
        "function version or alias. Autoscaling can move that number with a schedule or with a "
        "target utilization policy.",
        ["duckduckgo"],
    ),
    (
        "Lambda cold start latency: the numbers",
        "https://lumigo.io/blog/lambda-cold-start-latency/",
        "Across runtimes, a cold start is tens of milliseconds for a small Node function and "
        "several hundred for a JVM one. Provisioned concurrency takes the boot out of the "
        "measured request, and a warm pool keeps p99 flat.",
        ["google"],
    ),
    (
        "Provisioned concurrency and the deploy window",
        "https://www.vantage.sh/blog/provisioned-concurrency-deploy",
        "After a deploy, old environments drain while new ones initialize. Allocating "
        "provisioned concurrency to an alias lets the new version warm before traffic moves.",
        ["brave"],
    ),
    (
        "Lambda のコールドスタートを抑える",
        "https://zenn.dev/example/articles/lambda-provisioned-concurrency",
        "プロビジョニング済み同時実行を設定すると、コールドスタートがリクエストの経路から外れます。"
        "デプロイ直後の最初のリクエストも暖かい環境が処理します。",
        ["google", "bing"],
    ),
    (
        "AWS Lambda provisioned concurrency maliyeti",
        "https://example.com.tr/blog/lambda-provisioned-concurrency-maliyet",
        "Provisioned concurrency ayrılan süre boyunca ücretlendirilir. Soğuk başlangıcı "
        "engellemek için ayrılan eşzamanlılık, istek gelmese de faturalanır.",
        ["bing"],
    ),
    (
        "Cold starts are not the problem, deploy storms are",
        "https://medium.com/@ops/cold-starts-are-not-the-problem-1a2b3",
        "A single cold start is invisible. A hundred at once, after a deploy, is a latency "
        "cliff: every environment boots the same runtime, pulls the same layer and opens the "
        "same connection pool at the same second.",
        ["google"],
    ),
    (
        "Provisioned concurrency pricing in practice",
        "https://cloudcost.example.io/lambda-provisioned-concurrency-pricing",
        "You pay for concurrency-hours and for the requests served. A schedule that keeps a "
        "warm pool during business hours is cheaper than one that keeps it all week.",
        ["duckduckgo", "brave"],
    ),
    (
        "Serverless cold start benchmark 2024",
        "https://example-bench.example.dev/serverless-cold-start-2024",
        "We measured 12 runtimes on three clouds. Provisioned concurrency removed the tail on "
        "AWS, while the median barely moved because most requests already met a warm "
        "environment.",
        ["brave"],
    ),
    (
        "aws/aws-lambda-runtime-interface-emulator issue 42",
        "https://github.com/aws/aws-lambda-runtime-interface-emulator/issues/42",
        "Provisioned concurrency did not apply to the alias after a weighted rollout, so some "
        "requests still paid the cold start.",
        ["github"],
    ),
    (
        "How to keep Lambda warm without provisioned concurrency",
        "https://stackoverflow.com/questions/example/keep-lambda-warm",
        "A scheduled ping keeps one environment warm, but it cannot keep a hundred. Once the "
        "concurrency you need is above a handful, provisioned concurrency is the only honest "
        "answer.",
        ["stackoverflow", "google"],
    ),
    (
        "Lambda cold start: what actually happens",
        "https://theburningmonk.com/example/lambda-cold-start/",
        "Download the code, start the runtime, run the init phase, then the handler. Provisioned "
        "concurrency moves all of that ahead of the request.",
        ["duckduckgo"],
    ),
    (
        "Provisioned concurrency vs snapStart",
        "https://example.cloud/compare/provisioned-concurrency-snapstart",
        "SnapStart snapshots an initialized JVM and restores it; provisioned concurrency keeps "
        "whole environments warm. Both remove the boot, and they cost differently.",
        ["google", "bing"],
    ),
    (
        "Reddit: is provisioned concurrency worth it?",
        "https://reddit.com/r/aws/comments/example/is_provisioned_concurrency_worth_it",
        "For an API with a hard p99 target, yes. For a nightly batch job, no: the cold start is "
        "already outside the latency budget.",
        ["reddit"],
    ),
    (
        "Lambda concurrency limits explained",
        "https://docs.aws.amazon.com/lambda/latest/dg/lambda-concurrency.html",
        "Account concurrency, reserved concurrency and provisioned concurrency are three "
        "different pools. Provisioned concurrency is allocated to a version or alias and is "
        "billed while allocated.",
        ["google"],
    ),
    (
        "Scheduling provisioned concurrency with Application Auto Scaling",
        "https://docs.aws.amazon.com/autoscaling/application/userguide/scheduled-scaling.html",
        "A scheduled action raises the allocated concurrency before a known peak and lowers it "
        "after, which keeps the warm pool from becoming a fixed cost.",
        ["bing"],
    ),
    (
        "The cold start tax on serverless APIs",
        "https://engineering.example.com/cold-start-tax",
        "A deploy replaces every environment. Without a warm pool the first minute after a "
        "release serves the slowest requests of the day, and they land on real users.",
        ["brave", "google"],
    ),
    (
        "Provisioned concurrency with SAM and CDK",
        "https://example.dev/posts/provisioned-concurrency-sam-cdk",
        "Both define it on the alias, not on the function. The AutoPublishAlias property is what "
        "makes the warm pool follow a deploy.",
        ["devto"],
    ),
    (
        "Lambda cold starts in a VPC",
        "https://example.net/lambda-cold-starts-vpc",
        "Hyperplane ENIs removed most of the VPC cold start, but a function that opens a "
        "database connection in the handler still pays for it on every new environment.",
        ["duckduckgo"],
    ),
    (
        "Ask HN: how do you keep serverless latency flat?",
        "https://news.ycombinator.com/item?id=38112",
        "Provisioned concurrency for the request path, a queue for everything that can wait, and "
        "a deploy that warms before it shifts traffic.",
        ["hn"],
    ),
    (
        "On-demand vs provisioned concurrency: a cost model",
        "https://example-analytics.io/on-demand-vs-provisioned",
        "At a steady ten requests a second the on-demand price wins; at a bursty hundred with a "
        "p99 target, the warm pool does.",
        ["google"],
    ),
    (
        "AWS Lambda now supports provisioned concurrency in more regions",
        "https://aws.amazon.com/about-aws/whats-new/2024/provisioned-concurrency-regions/",
        "The feature is available in additional regions with the same per-concurrency-hour "
        "price.",
        ["bing"],
    ),
    (
        "冷启动をなくす設計",
        "https://qiita.com/example/items/cold-start-design",
        "プロビジョニング済み同時実行は、デプロイ後に新しいバージョンを温めてからトラフィックを"
        "移すときに効果があります。",
        ["google"],
    ),
    (
        "Soğuk başlangıç nedir?",
        "https://example.com.tr/blog/soguk-baslangic-nedir",
        "Sunucusuz bir fonksiyon ilk isteği aldığında çalışma ortamı sıfırdan başlatılır. "
        "Provisioned concurrency bu başlangıcı istek yolundan çıkarır.",
        ["bing"],
    ),
    (
        "Provisioned concurrency: the operational details",
        "https://example.engineering/provisioned-concurrency-operational-details",
        "Allocated concurrency is per version or alias, it scales with a policy, and it drains "
        "on its own schedule after a deploy. A warm pool is not a cache and cannot be shared "
        "between functions.",
        ["brave"],
    ),
    (
        "Lambda pricing page",
        "https://aws.amazon.com/lambda/pricing/",
        "Requests, duration and provisioned concurrency are billed separately. Provisioned "
        "concurrency is charged per GB-second while allocated.",
        ["google", "bing", "brave"],
    ),
    (
        "Why a warm pool still hits a cold database",
        "https://example.db/blog/warm-pool-cold-database",
        "A provisioned environment is warm for the runtime, not for your connection pool. The "
        "first query after init still pays for the handshake.",
        ["duckduckgo"],
    ),
]

# ------------------------------------------------------------------ medium

PRICE_ROWS = [
    (
        "AWS Lambda pricing",
        "https://aws.amazon.com/lambda/pricing/",
        "Provisioned concurrency costs $0.0000041667 per GB-second while allocated, plus the "
        "usual request and duration charges for what it serves.",
        ["google", "bing"],
    ),
    (
        "Provisioned Concurrency - AWS Lambda",
        "https://docs.aws.amazon.com/lambda/latest/dg/provisioned-concurrency.html",
        "You configure provisioned concurrency on a version or alias. Lambda keeps that many "
        "environments initialized and bills for the concurrency while it is allocated.",
        ["google"],
    ),
    (
        "How much does provisioned concurrency cost?",
        "https://www.serverless.com/blog/provisioned-concurrency-cost",
        "At 10 GB of memory and 5 environments held for a month, the concurrency charge is "
        "roughly $54, before any request is served.",
        ["duckduckgo", "brave"],
    ),
    (
        "Lambda cost calculator",
        "https://calculator.aws/#/createCalculator/Lambda",
        "Estimate requests, duration and provisioned concurrency for a function in one region.",
        ["bing"],
    ),
    (
        "Provisioned concurrency pricing explained",
        "https://cloudcost.example.io/lambda-provisioned-concurrency-cost",
        "The unit is GB-second of allocated concurrency: memory times the number of "
        "environments times the seconds they are held. A 1 GB environment held for an hour "
        "costs about $0.015.",
        ["google"],
    ),
    (
        "Is provisioned concurrency expensive?",
        "https://reddit.com/r/aws/comments/example/provisioned_concurrency_cost",
        "It is cheap for a small pool during business hours and expensive for a large pool held "
        "all month. The schedule matters more than the memory size.",
        ["reddit"],
    ),
    (
        "AWS Lambda provisioned concurrency fiyatı",
        "https://example.com.tr/blog/lambda-provisioned-concurrency-fiyat",
        "Ayrılan eşzamanlılık GB-saniye üzerinden ücretlendirilir; istek gelmese de ödeme "
        "yapılır. Aylık maliyet, bellek ve ayrılan ortam sayısıyla doğru orantılıdır.",
        ["bing"],
    ),
    (
        "Provisioned concurrency の料金",
        "https://zenn.dev/example/articles/provisioned-concurrency-price",
        "プロビジョニング済み同時実行は、確保している間 GB 秒単位で課金されます。",
        ["google"],
    ),
    (
        "Lambda warm pool cost at scale",
        "https://engineering.example.com/lambda-warm-pool-cost",
        "Fifty environments at 2 GB held for a working month: the concurrency line alone is "
        "about $1,080. That is the price of a flat p99.",
        ["brave"],
    ),
    (
        "Saving money on provisioned concurrency",
        "https://example.dev/posts/saving-on-provisioned-concurrency",
        "Schedule the pool, cap the peak, and let on-demand concurrency absorb the tail. Most "
        "teams hold a pool for hours it never needed.",
        ["devto"],
    ),
    (
        "Lambda pricing: requests, duration, concurrency",
        "https://example-analytics.io/lambda-pricing-model",
        "Three meters run at once for a provisioned function: allocated GB-seconds, served "
        "requests, and the duration of those requests.",
        ["google", "duckduckgo"],
    ),
    (
        "Provisioned concurrency cost per month calculator",
        "https://example-tools.dev/provisioned-concurrency-cost",
        "Enter memory, environment count and hours held; the page returns the monthly "
        "concurrency charge and the per-request duration charge separately.",
        ["brave"],
    ),
    (
        "Serverless cost comparison 2024",
        "https://example-bench.example.dev/serverless-cost-2024",
        "For a steady workload the warm pool is a fixed cost that on-demand pricing does not "
        "have. For a bursty one it is cheaper than the latency.",
        ["duckduckgo"],
    ),
    (
        "AWS Lambda free tier and provisioned concurrency",
        "https://docs.aws.amazon.com/lambda/latest/dg/gettingstarted-limits.html",
        "The free tier covers requests and duration, not provisioned concurrency. Allocated "
        "concurrency is billed from the first GB-second.",
        ["google"],
    ),
    (
        "How many environments should I keep warm?",
        "https://stackoverflow.com/questions/example/how-many-warm-environments",
        "Start at your p95 concurrency during the peak hour, then watch the utilization of the "
        "pool. A pool that is never used is a bill with no answer behind it.",
        ["stackoverflow"],
    ),
    (
        "Provisioned concurrency billing during a deploy",
        "https://example.cloud/blog/provisioned-concurrency-billing-deploy",
        "Old and new environments are both allocated while traffic shifts, so a deploy can "
        "double the concurrency charge for a short window.",
        ["bing"],
    ),
    (
        "Lambda cold start cost vs warm pool cost",
        "https://lumigo.io/blog/cold-start-cost-vs-warm-pool/",
        "A cold start is a few hundred milliseconds of duration plus the user's patience. The "
        "warm pool is a flat monthly line. Which is cheaper depends on how many requests meet "
        "the tail.",
        ["google"],
    ),
    (
        "Provisioned concurrency: a worked example",
        "https://example.engineering/provisioned-concurrency-worked-example",
        "1 GB, 20 environments, 12 hours a day for 30 days: 20 times 43200 GB-seconds, at "
        "$0.0000041667 each, is about $3.60 a month for the pool.",
        ["brave"],
    ),
    (
        "Reserved vs provisioned concurrency",
        "https://docs.aws.amazon.com/lambda/latest/dg/configuration-concurrency.html",
        "Reserved concurrency caps a function and is free; provisioned concurrency pre-warms "
        "environments and is billed.",
        ["google"],
    ),
    (
        "AWS Lambda cost optimization guide",
        "https://example.io/aws-lambda-cost-optimization",
        "Right-size memory first, then the warm pool: doubling memory doubles the concurrency "
        "charge as well as the duration charge.",
        ["duckduckgo"],
    ),
    (
        "Provisioned concurrency for a canary deploy",
        "https://example.net/provisioned-concurrency-canary",
        "Allocate the pool on the alias, not the version, so the canary and the stable version "
        "each pay only for the environments they hold.",
        ["bing"],
    ),
    (
        "Ask HN: what does your serverless bill look like?",
        "https://news.ycombinator.com/item?id=39220",
        "Most of ours is duration. The warm pool is $80 a month and it bought us a p99 under "
        "300 ms, which was the whole point.",
        ["hn"],
    ),
    (
        "Lambda のコストを下げる",
        "https://qiita.com/example/items/lambda-cost",
        "プロビジョニング済み同時実行の費用は、確保した環境の数と時間に比例します。",
        ["google"],
    ),
    (
        "Provisioned concurrency price per GB-second",
        "https://example-pricing.dev/lambda-pc-unit-price",
        "The published unit price differs by region; the arithmetic does not. Memory times "
        "environments times seconds is what the meter reads.",
        ["brave"],
    ),
    (
        "When provisioned concurrency is not worth the money",
        "https://medium.com/@ops/when-provisioned-concurrency-is-not-worth-it-4c5d6",
        "Batch jobs, nightly reports and internal tools rarely have a p99 target that a warm "
        "pool would protect. The cold start there is free.",
        ["google"],
    ),
    (
        "AWS Lambda concurrency quota increase",
        "https://docs.aws.amazon.com/servicequotas/latest/userguide/limits-lambda.html",
        "The default account concurrency is 1000. Provisioned concurrency is drawn from it and "
        "needs a quota increase above that.",
        ["bing", "google"],
    ),
]

# ------------------------------------------------------------------ deep vs

SQLITE_DUCKDB_ROWS = [
    (
        "SQLite vs DuckDB: which analytical engine fits?",
        "https://example-data.dev/sqlite-vs-duckdb",
        "SQLite is a row store built for transactional writes and a single writer. DuckDB is a "
        "columnar engine built for analytical scans over Parquet and CSV. The benchmark that "
        "matters is the shape of your query, not the size of the file.",
        ["google", "brave"],
    ),
    (
        "DuckDB benchmarks",
        "https://duckdb.org/docs/stable/guides/performance/benchmarks",
        "DuckDB reads Parquet directly and vectorizes execution. On TPC-H at scale factor 10 it "
        "runs the analytical queries in seconds where a row store takes minutes.",
        ["duckduckgo"],
    ),
    (
        "SQLite performance considerations",
        "https://www.sqlite.org/speed.html",
        "SQLite is fast for point lookups and small joins. Analytical scans over a wide table "
        "are not its workload, and the query planner has no column statistics to work with.",
        ["bing"],
    ),
    (
        "SQLite vs DuckDB analytics benchmark",
        "https://example-bench.example.dev/sqlite-vs-duckdb-analytics",
        "We ran the same nine analytical queries over the same 12 GB Parquet file. DuckDB "
        "finished each in under four seconds; SQLite needed an import first and then ran out of "
        "patience.",
        ["brave", "google"],
    ),
    (
        "Why we moved analytics from SQLite to DuckDB",
        "https://engineering.example.io/from-sqlite-to-duckdb",
        "The dashboards read the same Parquet files the pipeline wrote. DuckDB removed the "
        "import step and the nightly job went from forty minutes to three.",
        ["google"],
    ),
    (
        "DuckDB vs SQLite for a local analytics app",
        "https://news.ycombinator.com/item?id=37710",
        "If the app is an editor with a database behind it, SQLite. If the app is a dashboard "
        "over files, DuckDB. Both are embedded and both are excellent at their job.",
        ["hn"],
    ),
    (
        "SQLite in analytics: the limits",
        "https://example.net/sqlite-analytics-limits",
        "A row store pays for every column it does not read. A ten-column table scanned for two "
        "columns reads eight it will never use, and that is the whole story of the benchmark.",
        ["duckduckgo"],
    ),
    (
        "DuckDB: an embedded analytical database",
        "https://arxiv.org/abs/2204.07118",
        "DuckDB is an embeddable columnar database that executes analytical SQL over local "
        "files, with vectorized operators and a push-based execution model.",
        ["arxiv"],
    ),
    (
        "SQLite vs DuckDB: a fair comparison",
        "https://example.dev/posts/sqlite-vs-duckdb-fair",
        "The unfair comparison imports CSV into SQLite for twenty minutes and then times a "
        "query. The fair one times the whole job, import included, or reads Parquet in both.",
        ["devto"],
    ),
    (
        "Analytical queries in SQLite with extensions",
        "https://example.io/sqlite-analytical-extensions",
        "Extensions add functions, not a columnar storage engine. The scan still reads rows.",
        ["google"],
    ),
    (
        "DuckDB TPC-H results at scale factor 100",
        "https://duckdb.org/2024/benchmarks/tpch-sf100",
        "A single machine answers the full TPC-H set at SF100 in minutes, reading Parquet "
        "without a load step.",
        ["duckdb"],
    ),
    (
        "SQLite is not a toy database",
        "https://www.sqlite.org/whentouse.html",
        "SQLite is the right choice for an application file, a cache, a test fixture or a "
        "low-concurrency service. It is not a data warehouse.",
        ["bing", "google"],
    ),
    (
        "DuckDB vs SQLite benchmark: group by",
        "https://example-bench.example.dev/duckdb-sqlite-groupby",
        "Grouping a hundred million rows: DuckDB uses a radix-partitioned hash aggregate, SQLite "
        "builds a B-tree. The gap is an order of magnitude on the same machine.",
        ["brave"],
    ),
    (
        "Choosing an embedded database for analytics",
        "https://example-data.dev/choosing-embedded-analytics",
        "Read-mostly over files: DuckDB. Read-write with transactions: SQLite. Both are a "
        "library, and neither needs a server.",
        ["duckduckgo"],
    ),
    (
        "SQLite WAL mode and concurrent readers",
        "https://www.sqlite.org/wal.html",
        "Write-ahead logging lets readers and one writer proceed together, which is what makes "
        "SQLite a good fit for a local application with background reads.",
        ["bing"],
    ),
    (
        "DuckDB Parquet reader performance",
        "https://duckdb.org/docs/stable/data/parquet/overview",
        "Projection and filter pushdown mean a query that needs two columns reads two columns, "
        "which is where the analytical speed comes from.",
        ["duckdb", "google"],
    ),
    (
        "SQLite vs DuckDB for a data science notebook",
        "https://stackoverflow.com/questions/example/sqlite-vs-duckdb-notebook",
        "In a notebook, DuckDB over the raw files skips the load step entirely. SQLite wants the "
        "data imported first, and the import is the slow part.",
        ["stackoverflow"],
    ),
    (
        "A benchmark is a workload, not a database",
        "https://example.engineering/benchmark-is-a-workload",
        "The same two engines win different benchmarks because the benchmarks ask different "
        "questions. Publish the query, the data shape and the machine, or the number means "
        "nothing.",
        ["brave", "google"],
    ),
    (
        "DuckDB analytics on a laptop",
        "https://example.dev/posts/duckdb-on-a-laptop",
        "Ten GB of Parquet, a 16 GB laptop, and interactive latency for aggregations that used "
        "to need a cluster.",
        ["devto"],
    ),
    (
        "SQLite query planner and indexes",
        "https://www.sqlite.org/optoverview.html",
        "The planner chooses among indexes and join orders using the schema, not column "
        "statistics. ANALYZE adds a little, and the plan is still row-oriented.",
        ["bing"],
    ),
    (
        "DuckDB vs SQLite: memory use",
        "https://example-bench.example.dev/duckdb-sqlite-memory",
        "DuckDB spills to disk when the hash table outgrows memory; SQLite keeps a page cache "
        "and a B-tree. Peak RSS differs by workload, not by engine reputation.",
        ["google"],
    ),
    (
        "SQLite と DuckDB の使い分け",
        "https://zenn.dev/example/articles/sqlite-duckdb",
        "SQLite はトランザクション処理、DuckDB は分析処理に向いています。Parquet を直接読める"
        "点が DuckDB の強みです。",
        ["google"],
    ),
    (
        "SQLite ve DuckDB karşılaştırması",
        "https://example.com.tr/blog/sqlite-duckdb-karsilastirma",
        "SQLite satır tabanlıdır ve işlem odaklıdır. DuckDB sütun tabanlıdır ve analitik "
        "sorgularda öne çıkar.",
        ["bing"],
    ),
    (
        "DuckDB extensions: httpfs and postgres",
        "https://duckdb.org/docs/stable/extensions/overview",
        "Read over HTTP and attach a Postgres database, both from the same analytical engine.",
        ["duckdb"],
    ),
    (
        "SQLite JSON1 and analytical shortcuts",
        "https://www.sqlite.org/json1.html",
        "JSON functions make SQLite pleasant for documents, and they do not make it a columnar "
        "engine.",
        ["bing"],
    ),
    (
        "Benchmarking SQLite: the honest numbers",
        "https://example.io/benchmarking-sqlite-honest",
        "Measure the workload you have, on the machine you have, with the indexes you would "
        "actually create. The rest is a blog post.",
        ["google"],
    ),
]

SQLITE_DUCKDB_COMPARE_ROWS = [
    (
        "SQLite vs DuckDB comparison benchmark",
        "https://example-bench.example.dev/sqlite-vs-duckdb-analytics",
        "Nine analytical queries, one 12 GB Parquet file, same machine. DuckDB read the files "
        "directly; SQLite needed an import.",
        ["google", "bing"],
    ),
    (
        "DuckDB vs SQLite: comparison and benchmark",
        "https://example-data.dev/sqlite-vs-duckdb",
        "A comparison of the two embedded engines on analytical and transactional workloads, "
        "with the queries and the data published.",
        ["duckduckgo"],
    ),
    (
        "SQLite vs DuckDB: full benchmark suite",
        "https://example.dev/posts/sqlite-vs-duckdb-fair",
        "The suite times the whole job including the load step, which is the only way the two "
        "engines are comparable on a file-backed workload.",
        ["brave"],
    ),
    (
        "DuckDB benchmarks",
        "https://duckdb.org/docs/stable/guides/performance/benchmarks",
        "TPC-H and TPC-DS results at several scale factors, with the hardware named.",
        ["duckdb"],
    ),
    (
        "SQLite performance considerations",
        "https://www.sqlite.org/speed.html",
        "What SQLite is fast at, measured, and what it is not.",
        ["bing"],
    ),
    (
        "A benchmark is a workload, not a database",
        "https://example.engineering/benchmark-is-a-workload",
        "Publish the query, the data shape and the machine, or the number means nothing.",
        ["google"],
    ),
    (
        "DuckDB vs SQLite benchmark: group by",
        "https://example-bench.example.dev/duckdb-sqlite-groupby",
        "Radix-partitioned hash aggregate against a B-tree, on the same hundred million rows.",
        ["brave"],
    ),
    (
        "Why we moved analytics from SQLite to DuckDB",
        "https://engineering.example.io/from-sqlite-to-duckdb",
        "The nightly job went from forty minutes to three, and the import step disappeared.",
        ["google"],
    ),
    (
        "SQLite vs DuckDB: memory use",
        "https://example-bench.example.dev/duckdb-sqlite-memory",
        "Peak RSS for the same aggregation, measured with both engines spilling to disk.",
        ["duckduckgo"],
    ),
    (
        "DuckDB TPC-H results at scale factor 100",
        "https://duckdb.org/2024/benchmarks/tpch-sf100",
        "The full TPC-H set at SF100 on one machine, reading Parquet without a load step.",
        ["duckdb"],
    ),
    (
        "SQLite in analytics: the limits",
        "https://example.net/sqlite-analytics-limits",
        "A row store pays for every column it does not read, which is the whole story of the "
        "analytical benchmark.",
        ["bing"],
    ),
    (
        "DuckDB vs SQLite for a local analytics app",
        "https://news.ycombinator.com/item?id=37710",
        "Editor with a database behind it: SQLite. Dashboard over files: DuckDB.",
        ["hn"],
    ),
    (
        "Choosing an embedded database for analytics",
        "https://example-data.dev/choosing-embedded-analytics",
        "Read-mostly over files: DuckDB. Read-write with transactions: SQLite.",
        ["duckduckgo"],
    ),
    (
        "Benchmarking SQLite: the honest numbers",
        "https://example.io/benchmarking-sqlite-honest",
        "Measure the workload you have, with the indexes you would actually create.",
        ["google"],
    ),
    (
        "SQLite vs DuckDB for a data science notebook",
        "https://stackoverflow.com/questions/example/sqlite-vs-duckdb-notebook",
        "DuckDB over the raw files skips the load step; SQLite wants an import first.",
        ["stackoverflow"],
    ),
    (
        "DuckDB: an embedded analytical database",
        "https://arxiv.org/abs/2204.07118",
        "An embeddable columnar database with vectorized operators and a push-based execution "
        "model.",
        ["arxiv"],
    ),
    (
        "SQLite と DuckDB の使い分け",
        "https://zenn.dev/example/articles/sqlite-duckdb",
        "分析処理には DuckDB、トランザクション処理には SQLite が向いています。",
        ["google"],
    ),
    (
        "DuckDB Parquet reader performance",
        "https://duckdb.org/docs/stable/data/parquet/overview",
        "Projection and filter pushdown: a query that needs two columns reads two columns.",
        ["duckdb"],
    ),
    (
        "SQLite query planner and indexes",
        "https://www.sqlite.org/optoverview.html",
        "The planner chooses among indexes and join orders using the schema.",
        ["bing"],
    ),
    (
        "SQLite vs DuckDB: a fair comparison",
        "https://example.dev/posts/sqlite-vs-duckdb-fair",
        "The unfair comparison imports CSV for twenty minutes and then times a query.",
        ["brave"],
    ),
]

SQLITE_DUCKDB_TRADEOFF_ROWS = [
    (
        "SQLite vs DuckDB: the tradeoffs",
        "https://example-data.dev/sqlite-vs-duckdb",
        "Write concurrency against scan throughput, one writer against many readers, a file "
        "format against Parquet. The tradeoff is the workload.",
        ["google", "duckduckgo"],
    ),
    (
        "The tradeoff between row and column storage",
        "https://example-data.dev/row-vs-column-tradeoff",
        "A row store wins on point updates and small reads. A column store wins on wide scans "
        "and compression. Neither is a mistake.",
        ["bing"],
    ),
    (
        "DuckDB vs SQLite: tradeoffs in practice",
        "https://example.dev/posts/sqlite-vs-duckdb-fair",
        "What you give up when you move an application database to an analytical engine: "
        "transactions, a stable file format, and the ability to write from two processes.",
        ["brave"],
    ),
    (
        "Why we moved analytics from SQLite to DuckDB",
        "https://engineering.example.io/from-sqlite-to-duckdb",
        "The tradeoff we accepted was a read-only analytical copy next to the transactional "
        "database.",
        ["google"],
    ),
    (
        "DuckDB concurrency and the single writer",
        "https://duckdb.org/docs/stable/connect/concurrency",
        "One process writes; many can read. That is the same shape as SQLite in WAL mode, with "
        "a different cost profile.",
        ["duckdb"],
    ),
    (
        "SQLite WAL mode and concurrent readers",
        "https://www.sqlite.org/wal.html",
        "Write-ahead logging lets readers and one writer proceed together.",
        ["bing"],
    ),
    (
        "SQLite in analytics: the limits",
        "https://example.net/sqlite-analytics-limits",
        "The tradeoff is paid per column at scan time.",
        ["duckduckgo"],
    ),
    (
        "DuckDB vs SQLite for a local analytics app",
        "https://news.ycombinator.com/item?id=37710",
        "Both are embedded, both are a library, and the tradeoff is which workload you have.",
        ["hn"],
    ),
    (
        "A benchmark is a workload, not a database",
        "https://example.engineering/benchmark-is-a-workload",
        "The tradeoff a benchmark hides is the one your workload cares about.",
        ["google"],
    ),
    (
        "Choosing an embedded database for analytics",
        "https://example-data.dev/choosing-embedded-analytics",
        "Read-mostly over files against read-write with transactions.",
        ["duckduckgo"],
    ),
    (
        "DuckDB: an embedded analytical database",
        "https://arxiv.org/abs/2204.07118",
        "The design tradeoffs of an embeddable columnar engine: vectorized execution and a "
        "push-based pipeline.",
        ["arxiv"],
    ),
    (
        "SQLite query planner and indexes",
        "https://www.sqlite.org/optoverview.html",
        "The planner trades plan quality for a schema-only model.",
        ["bing"],
    ),
    (
        "DuckDB vs SQLite benchmark: group by",
        "https://example-bench.example.dev/duckdb-sqlite-groupby",
        "The tradeoff measured: aggregation throughput against point-read latency.",
        ["brave"],
    ),
    (
        "Should you use DuckDB in production?",
        "https://example.io/duckdb-in-production",
        "As an analytical read layer, yes. As the only database behind a write-heavy service, "
        "the tradeoff is wrong.",
        ["google"],
    ),
    (
        "SQLite is not a toy database",
        "https://www.sqlite.org/whentouse.html",
        "The tradeoff SQLite makes is deliberate: one file, one writer, no server.",
        ["bing", "google"],
    ),
    (
        "DuckDB extensions: httpfs and postgres",
        "https://duckdb.org/docs/stable/extensions/overview",
        "Reading over HTTP and attaching Postgres changes the operational tradeoff.",
        ["duckdb"],
    ),
    (
        "SQLite vs DuckDB: memory use",
        "https://example-bench.example.dev/duckdb-sqlite-memory",
        "The memory tradeoff: a page cache against a spilling hash table.",
        ["duckduckgo"],
    ),
    (
        "SQLite ve DuckDB karşılaştırması",
        "https://example.com.tr/blog/sqlite-duckdb-karsilastirma",
        "SQLite işlem odaklı, DuckDB analitik odaklıdır; seçim iş yüküne bağlıdır.",
        ["bing"],
    ),
    (
        "Benchmarking SQLite: the honest numbers",
        "https://example.io/benchmarking-sqlite-honest",
        "The tradeoff a benchmark usually hides is the load step.",
        ["google"],
    ),
    (
        "DuckDB TPC-H results at scale factor 100",
        "https://duckdb.org/2024/benchmarks/tpch-sf100",
        "What the scan throughput buys at SF100, and what it costs in memory.",
        ["duckdb"],
    ),
]

# ------------------------------------------------------------------ turkish

TURKISH_ROWS = [
    (
        "Zorunlu deprem sigortası (DASK) nedir?",
        "https://www.dask.gov.tr/deprem-sigortasi-nedir",
        "Zorunlu deprem sigortası, konutların deprem riskine karşı güvence altına alınmasını "
        "sağlar. Kanun gereği tapu işlemlerinde ve konut kredilerinde poliçe istenir.",
        ["google", "bing"],
    ),
    (
        "Deprem sigortası zorunlu mu?",
        "https://example.com.tr/blog/deprem-sigortasi-zorunlu-mu",
        "Zorunlu deprem sigortası yaptırmak, 6305 sayılı kanun kapsamında konut sahipleri için "
        "zorunludur. Poliçe olmadan tapu devri yapılamaz.",
        ["google"],
    ),
    (
        "DASK poliçe sorgulama",
        "https://www.dask.gov.tr/police-sorgulama",
        "Poliçe numarası veya adres bilgisiyle zorunlu deprem sigortası kaydını sorgulayın.",
        ["bing"],
    ),
    (
        "Zorunlu deprem sigortası primleri",
        "https://www.dask.gov.tr/prim-tarifesi",
        "Prim, konutun yapı tarzına, yaşına ve bulunduğu deprem bölgesine göre belirlenir. "
        "2024 tarifesi betonarme konutlar için metrekare başına sabit bir tutar öngörür.",
        ["google", "bing"],
    ),
    (
        "Deprem sigortası zorunlu mu, kapsamı ne?",
        "https://example.com.tr/haber/deprem-sigortasi-kapsami",
        "Zorunlu deprem sigortası deprem ve depremin yol açtığı yangın, infilak ve yer "
        "kaymasını kapsar. Eşyalar ve iş yerleri kapsam dışıdır.",
        ["bing"],
    ),
    (
        "DASK zorunlu mu yoksa isteğe bağlı mı?",
        "https://example.net/sigorta/dask-zorunlu-mu",
        "Kat mülkiyeti kanunu kapsamındaki konutlar için zorunludur; köy yerleşimleri ve "
        "kamu binaları kapsam dışındadır.",
        ["google", "duckduckgo"],
    ),
    (
        "Deprem sigortası yaptırmazsam ne olur?",
        "https://example.com.tr/blog/deprem-sigortasi-yaptirmazsam",
        "Tapu devri ve konut kredisi işlemleri yapılamaz; ayrıca deprem hasarında devlet "
        "desteği alınamaz.",
        ["google"],
    ),
    (
        "Zorunlu deprem sigortası fiyatları 2024",
        "https://example-sigorta.io/dask-fiyatlari-2024",
        "100 metrekare betonarme bir konut için yıllık prim, bölge katsayısına göre değişir. "
        "Poliçe tutarı konutun yeniden yapım maliyetini aşamaz.",
        ["bing", "google"],
    ),
    (
        "DASK hasar ödemesi nasıl yapılır?",
        "https://www.dask.gov.tr/hasar-islemleri",
        "Hasar bildirimi sonrası eksper incelemesi yapılır ve poliçe limiti dahilinde ödeme "
        "gerçekleştirilir.",
        ["bing"],
    ),
    (
        "Zorunlu deprem sigortası hakkında sık sorulan sorular",
        "https://example.com.tr/sss/deprem-sigortasi",
        "Poliçe her yıl yenilenir. Konut el değiştirirse poliçe yeni malike devredilebilir.",
        ["google"],
    ),
    (
        "Deprem sigortası ile DASK arasındaki fark",
        "https://example-sigorta.io/deprem-sigortasi-dask-farki",
        "DASK zorunlu teminatı verir; özel sigorta şirketleri konut ve eşya için ek teminat "
        "sunar.",
        ["duckduckgo"],
    ),
    (
        "Zorunlu deprem sigortası kanunu",
        "https://www.mevzuat.gov.tr/mevzuat?MevzuatNo=6305",
        "6305 sayılı Afet Riski Altındaki Alanların Dönüştürülmesi Hakkında Kanun, zorunlu "
        "deprem sigortasını düzenler.",
        ["google"],
    ),
    (
        "DASK poliçesi olmadan tapu devri yapılır mı?",
        "https://example.com.tr/blog/dask-olmadan-tapu-devri",
        "Tapu müdürlükleri zorunlu deprem sigortası poliçesi olmadan devir işlemini "
        "tamamlamaz.",
        ["bing"],
    ),
    (
        "Deprem sigortası primini kim öder?",
        "https://example.net/sigorta/deprem-sigortasi-prim",
        "Primi konut sahibi öder. Kiracı için zorunlu deprem sigortası yükümlülüğü yoktur.",
        ["google"],
    ),
    (
        "Zorunlu deprem sigortası teminat limiti",
        "https://www.dask.gov.tr/teminat-limitleri",
        "Teminat limiti her yıl güncellenir ve konutun brüt metrekare alanıyla sınırlıdır.",
        ["bing"],
    ),
    (
        "Deprem sigortası zorunlu mu? Uzman görüşü",
        "https://example.com.tr/roportaj/deprem-sigortasi-uzman",
        "Zorunluluk denetimi tapu ve kredi aşamasında işliyor; sigortasız konut sayısı hala "
        "yüksek.",
        ["google", "bing"],
    ),
    (
        "DASK 地震保険",
        "https://example.jp/blog/dask-jishin-hoken",
        "トルコの義務地震保険 DASK についての解説です。",
        ["google"],
    ),
    (
        "Zorunlu deprem sigortası yenileme",
        "https://example-sigorta.io/dask-yenileme",
        "Poliçe bitiş tarihinden önce yenileme yapılmazsa teminat kesintiye uğrar.",
        ["duckduckgo"],
    ),
    (
        "Deprem sigortası zorunlu mu sorusuna kısa cevap",
        "https://example.net/sigorta/kisa-cevap",
        "Evet, kat mülkiyetli konutlarda zorunludur.",
        ["bing"],
    ),
    (
        "DASK prim hesaplama aracı",
        "https://example-tools.com.tr/dask-prim-hesaplama",
        "İl, ilçe, yapı tarzı ve metrekare bilgisiyle yaklaşık primi hesaplayın.",
        ["google"],
    ),
]

# ---------------------------------------------------------------- limit 30

RUNTIME_ROWS = [
    (
        "Tokio: an asynchronous runtime for Rust",
        "https://tokio.rs/",
        "Tokio is a multi-threaded runtime with a work-stealing scheduler, an async I/O reactor "
        "and timers. It is the runtime most of the ecosystem is built against.",
        ["google", "brave"],
    ),
    (
        "The Tokio tutorial",
        "https://tokio.rs/tokio/tutorial",
        "Tasks, channels, shared state and select. The tutorial builds a small Redis client to "
        "show what the runtime does for a request.",
        ["duckduckgo"],
    ),
    (
        "tokio-rs/tokio: a runtime for writing reliable network applications",
        "https://github.com/tokio-rs/tokio",
        "A runtime for writing reliable, asynchronous, and slim applications with the Rust "
        "programming language.",
        ["github", "google"],
    ),
    (
        "Async in depth: the Rust async book",
        "https://rust-lang.github.io/async-book/",
        "Futures, executors, wakers and the poll model. A runtime is an executor plus a reactor "
        "plus a set of work-stealing queues.",
        ["google"],
    ),
    (
        "async-std: async version of the Rust standard library",
        "https://async.rs/",
        "async-std mirrors the standard library's API with async versions of its types and "
        "traits, and ships its own runtime.",
        ["bing", "duckduckgo"],
    ),
    (
        "async-rs/async-std",
        "https://github.com/async-rs/async-std",
        "Async version of the Rust standard library. The project is now in maintenance mode.",
        ["github"],
    ),
    (
        "smol: a small and fast async runtime",
        "https://github.com/smol-rs/smol",
        "A small async runtime built from async-executor, async-io and a handful of other "
        "crates. One dependency tree, no macros required.",
        ["github", "google"],
    ),
    (
        "Comparing Rust async runtimes",
        "https://example-bench.example.dev/rust-async-runtimes",
        "Throughput, tail latency and memory across Tokio, async-std, smol and glommio on the "
        "same echo server, with the benchmark harness published.",
        ["brave", "google"],
    ),
    (
        "Rust async runtime comparison: the numbers",
        "https://example.io/rust-async-runtime-numbers",
        "The comparison that matters is not requests per second at saturation but the shape of "
        "the tail: a work-stealing runtime keeps p99 flat where a single-threaded one queues.",
        ["duckduckgo"],
    ),
    (
        "glommio: thread-per-core async runtime",
        "https://github.com/DataDog/glommio",
        "A thread-per-core crate with io_uring at its base. Latency first, at the cost of "
        "portability.",
        ["github"],
    ),
    (
        "monoio: a thread-per-core runtime",
        "https://github.com/bytedance/monoio",
        "A Rust async runtime based on io_uring, built for a thread-per-core architecture.",
        ["github"],
    ),
    (
        "embassy: async in no_std",
        "https://embassy.dev/",
        "An async runtime for embedded systems: no heap, no threads, one executor per core and "
        "a timer queue driven by the hardware.",
        ["google"],
    ),
    (
        "Why we chose Tokio over async-std",
        "https://engineering.example.io/tokio-over-async-std",
        "Ecosystem, not benchmarks. Every crate we needed was tested against Tokio first, and "
        "the runtime is a decision you make once.",
        ["brave"],
    ),
    (
        "A comparison of Rust async runtimes for network services",
        "https://example.engineering/rust-async-runtime-comparison",
        "Four runtimes, one HTTP service, three machines. Tokio led on throughput, glommio on "
        "p99 under load, and smol on binary size and compile time.",
        ["google"],
    ),
    (
        "Reddit: is async-std dead?",
        "https://reddit.com/r/rust/comments/example/is_async_std_dead",
        "Maintenance mode is not dead. The standard library's async traits changed what a "
        "second runtime has to offer.",
        ["reddit"],
    ),
    (
        "Rust 非同期ランタイム比較",
        "https://zenn.dev/example/articles/rust-async-runtime",
        "Tokio、async-std、smol のスループットとレイテンシを同じ条件で比較しました。",
        ["google"],
    ),
    (
        "Rust asenkron çalışma zamanları karşılaştırması",
        "https://example.com.tr/blog/rust-async-runtime-karsilastirma",
        "Tokio, async-std ve smol arasındaki farklar: iş çalma, io_uring desteği ve derleme "
        "süresi.",
        ["bing"],
    ),
    (
        "Rust 异步运行时对比",
        "https://example.cn/blog/rust-async-runtime",
        "比较 Tokio、async-std 与 smol 的吞吐量与尾延迟。",
        ["baidu"],
    ),
    (
        "The state of async Rust in 2024",
        "https://example.dev/posts/state-of-async-rust-2024",
        "Async traits landed, the ecosystem consolidated on Tokio, and io_uring runtimes became "
        "a real alternative for latency-sensitive services.",
        ["devto", "google"],
    ),
    (
        "How a work-stealing scheduler works",
        "https://example.io/how-work-stealing-works",
        "Each worker owns a deque, pushes to its own head and steals from the tail of another. "
        "Tokio and async-executor both use this shape.",
        ["google"],
    ),
    (
        "single-threaded vs multi-threaded async runtimes",
        "https://example.engineering/single-vs-multi-threaded-async",
        "The comparison is about contention: a thread-per-core runtime avoids cross-core "
        "synchronization and pays for it with uneven load.",
        ["brave"],
    ),
    (
        "tokio vs async-std benchmark",
        "https://example-bench.example.dev/tokio-async-std",
        "The same echo server on both runtimes, 10k concurrent connections, one machine. The "
        "gap is smaller than the blog posts suggest.",
        ["duckduckgo"],
    ),
    (
        "Rust async runtime overhead measured",
        "https://example.io/rust-async-overhead",
        "Task spawn, wake and context switch cost, measured per operation for each runtime.",
        ["google"],
    ),
    (
        "Ask HN: which Rust async runtime do you use?",
        "https://news.ycombinator.com/item?id=38901",
        "Tokio, because everything else assumes it. smol for small tools where the dependency "
        "tree matters more than the throughput.",
        ["hn"],
    ),
    (
        "async-std maintenance mode announcement",
        "https://github.com/async-rs/async-std/issues/example",
        "The project is looking for maintainers. The runtime still works; the ecosystem has "
        "moved.",
        ["github"],
    ),
    (
        "Rust runtime comparison: compile time and binary size",
        "https://example.dev/posts/rust-runtime-build-cost",
        "A hello-world service: smol builds fastest and smallest, Tokio the slowest and "
        "largest, and the difference is the feature set each runtime carries.",
        ["devto"],
    ),
    (
        "io_uring and the new generation of Rust runtimes",
        "https://example.engineering/io-uring-rust-runtimes",
        "Submission queues remove a syscall per operation. glommio and monoio are built on it; "
        "Tokio has an optional path.",
        ["google", "brave"],
    ),
    (
        "The Rust async ecosystem in one page",
        "https://example.io/rust-async-ecosystem",
        "Futures, executors, reactors, and which crate provides each piece in the Tokio, "
        "async-std and smol stacks.",
        ["duckduckgo"],
    ),
    (
        "Tokio vs smol: a fair comparison",
        "https://example.engineering/tokio-vs-smol",
        "Same workload, same machine, both runtimes at their defaults. smol's single-threaded "
        "executor is not a disadvantage for an I/O-bound proxy.",
        ["brave"],
    ),
    (
        "Why async Rust is hard",
        "https://example.io/why-async-rust-is-hard",
        "Pin, lifetimes across await points, and the split between a future and the runtime "
        "that polls it.",
        ["google"],
    ),
    (
        "Rust async runtime benchmark methodology",
        "https://example-bench.example.dev/methodology",
        "Warmup, connection reuse, CPU pinning and the load generator, all published so the "
        "numbers can be reproduced.",
        ["duckduckgo"],
    ),
    (
        "embassy vs tokio for embedded Linux",
        "https://example.engineering/embassy-vs-tokio",
        "On a full Linux userland the comparison is mostly about footprint; on bare metal only "
        "one of them runs.",
        ["brave"],
    ),
    (
        "Rust runtime comparison: memory per connection",
        "https://example.io/rust-runtime-memory-per-connection",
        "Task size, buffer size and the allocator. A runtime that allocates per task pays for "
        "every idle connection.",
        ["google"],
    ),
    (
        "async-std vs smol",
        "https://example-bench.example.dev/async-std-smol",
        "Two small runtimes compared on the same proxy workload, with the dependency trees "
        "listed.",
        ["duckduckgo"],
    ),
    (
        "Tokio console: debugging an async runtime",
        "https://tokio.rs/blog/2024/tokio-console",
        "A tool that shows the tasks, their poll times and the resources they wait on.",
        ["google"],
    ),
    (
        "Rust async runtime comparison: a survey",
        "https://example.engineering/rust-async-runtime-survey",
        "Twelve runtimes, their scheduling model, their I/O backend and their maintenance "
        "status.",
        ["brave", "google"],
    ),
    (
        "The cost of a context switch in async Rust",
        "https://example.io/async-context-switch-cost",
        "Measured per wake: the difference between a ready queue pop and a thread wake is an "
        "order of magnitude.",
        ["google"],
    ),
    (
        "Reddit: smol vs tokio for a small CLI",
        "https://reddit.com/r/rust/comments/example/smol_vs_tokio_cli",
        "For a CLI that makes three requests, the runtime is not the bottleneck. Pick the "
        "smaller dependency tree.",
        ["reddit"],
    ),
    (
        "Rust runtime comparison: HTTP throughput",
        "https://example-bench.example.dev/rust-http-throughput",
        "Hyper on Tokio against a hand-written service on smol, same machine, same payload.",
        ["duckduckgo"],
    ),
    (
        "What a runtime actually does",
        "https://example.io/what-a-runtime-does",
        "It polls futures, parks threads, drives timers and hands I/O readiness back to the "
        "tasks that asked for it.",
        ["google"],
    ),
    (
        "Monoio and the thread-per-core model",
        "https://example.engineering/monoio-thread-per-core",
        "One reactor per core, no work stealing, and a latency profile that is flat until one "
        "core saturates.",
        ["brave"],
    ),
    (
        "Rust async runtime comparison: tail latency",
        "https://example.io/rust-runtime-tail-latency",
        "p50 is the same everywhere. p99 separates the runtimes, and the gap is scheduling, "
        "not syscalls.",
        ["google"],
    ),
    (
        "Tokio features: which ones do you need?",
        "https://example.dev/posts/tokio-features",
        "The full feature set pulls a timer, a reactor and a multi-threaded scheduler. A "
        "single-threaded service needs fewer.",
        ["devto"],
    ),
    (
        "Rust runtime comparison: startup time",
        "https://example-bench.example.dev/rust-runtime-startup",
        "A runtime that spawns N workers pays N thread creations before the first request.",
        ["duckduckgo"],
    ),
    (
        "async-std の今後",
        "https://zenn.dev/example/articles/async-std-future",
        "async-std はメンテナンスモードに入り、Tokio が事実上の標準になりました。",
        ["google"],
    ),
    (
        "Rust async runtime comparison: the short version",
        "https://example.io/rust-async-runtime-short",
        "Tokio for a service, smol for a tool, embassy for a microcontroller, and measure "
        "before you believe any of it.",
        ["brave"],
    ),
    (
        "glommio vs tokio latency",
        "https://example-bench.example.dev/glommio-tokio",
        "io_uring against epoll on the same NVMe box, with the tail measured under write load.",
        ["duckduckgo"],
    ),
    (
        "Rust runtime comparison: CPU efficiency",
        "https://example.io/rust-runtime-cpu",
        "Requests per CPU-second, which is the number a cloud bill reads.",
        ["google"],
    ),
    (
        "Why work stealing helps a mixed workload",
        "https://example.engineering/why-work-stealing",
        "A slow task on one core does not starve the others when the queue can be stolen from.",
        ["brave"],
    ),
    (
        "Rust runtime comparison: ecosystem fit",
        "https://example.dev/posts/rust-runtime-ecosystem-fit",
        "Hyper, Tonic, Axum and SQLx assume Tokio. A runtime is chosen by its neighbours.",
        ["devto"],
    ),
    (
        "smol の設計",
        "https://zenn.dev/example/articles/smol-design",
        "小さなクレートの組み合わせで非同期ランタイムを構成する設計について。",
        ["google"],
    ),
    (
        "Rust async runtime comparison: concurrency models",
        "https://example.engineering/rust-runtime-concurrency-models",
        "Work stealing, thread per core and a single-threaded executor, and what each does to "
        "the shape of the tail.",
        ["google"],
    ),
    (
        "Rust runtime comparison: a checklist",
        "https://example.io/rust-runtime-checklist",
        "I/O backend, scheduler, timer resolution, cancellation behaviour and maintenance "
        "status, in that order.",
        ["duckduckgo"],
    ),
    (
        "Tokio vs glommio for a database proxy",
        "https://example.engineering/tokio-vs-glommio-proxy",
        "The proxy is latency-bound, so io_uring was worth the portability cost. The "
        "comparison includes the migration effort.",
        ["brave"],
    ),
    (
        "Rust runtime comparison: what we learned",
        "https://example.dev/posts/rust-runtime-what-we-learned",
        "Measure on your hardware. The published comparisons disagreed with each other, and "
        "both were honest.",
        ["devto"],
    ),
    (
        "Rust async runtime comparison: cancellation",
        "https://example.io/rust-runtime-cancellation",
        "Dropping a future is the cancellation primitive. How quickly the runtime notices "
        "differs.",
        ["google"],
    ),
    (
        "A minimal async runtime in 200 lines",
        "https://example.io/minimal-async-runtime",
        "An executor, a waker and a park/unpark loop. It explains what the big runtimes add.",
        ["google"],
    ),
    (
        "Rust runtime comparison: documentation",
        "https://example.engineering/rust-runtime-docs",
        "The tutorial, the API docs and the examples, compared as a first-week experience.",
        ["brave"],
    ),
    (
        "Rust async runtime comparison: the conclusion",
        "https://example.io/rust-runtime-conclusion",
        "There is no fastest runtime, only a workload that fits one. Tokio is the safe default "
        "and smol is the small one.",
        ["duckduckgo"],
    ),
]

_PAYLOADS = [
    _payload("django migrations squash", DJANGO_ROWS, [["mojeek", "timeout"]]),
    _payload(
        "how does provisioned concurrency keep lambda cold starts away after a deploy",
        LAMBDA_ROWS,
        [["startpage", "HTTP 429"]],
    ),
    _payload("how much does provisioned concurrency cost for lambda functions", PRICE_ROWS),
    _payload("sqlite vs duckdb analytics", SQLITE_DUCKDB_ROWS),
    _payload("sqlite duckdb analytics comparison benchmark", SQLITE_DUCKDB_COMPARE_ROWS),
    _payload("sqlite duckdb analytics tradeoff", SQLITE_DUCKDB_TRADEOFF_ROWS),
    _payload(
        "provisioned concurrency lambda starts",
        [
            (
                "Provisioned concurrency: the short version",
                "https://docs.aws.amazon.com/lambda/latest/dg/provisioned-concurrency.html",
                "Allocate concurrency to an alias and the environment is initialized before the "
                "request arrives.",
                ["google"],
            ),
            (
                "Warming a Lambda pool before traffic moves",
                "https://example.engineering/warming-a-lambda-pool",
                "A deploy warms the new alias while the old one drains, which is what keeps the "
                "first request after a release off the cold path.",
                ["brave"],
            ),
            (
                "Lambda cold start: provisioned concurrency",
                "https://lumigo.io/blog/lambda-cold-start-latency/",
                "Provisioned concurrency removes the boot from the measured request.",
                ["duckduckgo"],
            ),
            (
                "Serverless provisioned concurrency guide",
                "https://www.serverless.com/blog/provisioned-concurrency",
                "Keep environments initialized and scale the pool with a schedule.",
                ["bing"],
            ),
        ],
    ),
    _payload("deprem sigortası zorunlu mu", TURKISH_ROWS),
    _payload("rust async runtime comparison", RUNTIME_ROWS),
]

# Keyed by the exact q= value wsc sends, because that is what the fake server is asked for.
CASES = {payload["query"]: payload for payload in _PAYLOADS}

# The server answers any other q= with this fixed empty answer. It is logged as a miss, so a
# changed query spelling is visible instead of silently measured against different data.
EMPTY = _payload("", [])
