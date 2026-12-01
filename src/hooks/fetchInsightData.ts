const REPO = 'https://api.github.com/repos/Vihaan2012-cmyk/A380-For-X-Plane-12-Based-on-The-FBW-A380';

const lastPage = (res: Response) => res.headers.get('Link')?.match(/&page=(\d+)>; rel="last"/)?.[1] ?? '0';

const short = (n: number) => (n >= 1000 ? `${Math.floor(n / 1000)}K+` : String(n));

// eslint-disable-next-line camelcase
type Release = { assets: { name: string, download_count: number }[] };

export const fetchInsightData = async () => {
    const [downloads, commitCount, contributorCount] = await Promise.all([
        fetch(`${REPO}/releases?per_page=100`)
            .then((res) => res.json() as Promise<Release[]>)
            .then((releases) => short(releases.flatMap((r) => r.assets).filter((a) => a.name.endsWith('part1.zip')).reduce((n, a) => n + a.download_count, 0)))
            .catch(() => '0'),
        fetch(`${REPO}/commits?per_page=1`).then(lastPage).catch(() => '0'),
        fetch(`${REPO}/contributors?per_page=1&anon=1`).then(lastPage).catch(() => '0'),
    ]);

    return {
        downloads,
        commitCount,
        contributorCount,
    };
};
