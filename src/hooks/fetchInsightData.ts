const REPO = 'https://api.github.com/repos/Vihaan2012-cmyk/A380-For-X-Plane-12-Based-on-The-FBW-A380';

const exact = (n: number) => n.toLocaleString('en-US');

// eslint-disable-next-line camelcase
type Release = { assets: { name: string, download_count: number }[] };

// eslint-disable-next-line camelcase
type Repo = { stargazers_count: number, forks_count: number };

export const fetchInsightData = async () => {
    const [downloads, repo] = await Promise.all([
        fetch(`${REPO}/releases?per_page=100`)
            .then((res) => res.json() as Promise<Release[]>)
            .then((releases) => exact(releases.flatMap((r) => r.assets).filter((a) => a.name.endsWith('part1.zip')).reduce((n, a) => n + a.download_count, 0)))
            .catch(() => '-'),
        fetch(REPO)
            .then((res) => res.json() as Promise<Repo>)
            .then((r) => ({ stars: exact(r.stargazers_count), forks: exact(r.forks_count) }))
            .catch(() => ({ stars: '-', forks: '-' })),
    ]);

    return { downloads, ...repo };
};
