export interface GithubRelease {
  name: string;
  publishedAt: Date;
  htmlUrl: string;
  body: string;
}

interface GithubApiRelease {
  name: string | null;
  tag_name: string;
  published_at: string;
  html_url: string;
  body: string | null;
  draft: boolean;
  prerelease: boolean;
}

// The release mirror (distribution/worker) answers for the official repository; GitHub's API is the fallback.
const MIRROR = 'https://fbw-a380x-xp-releases.cdnv1.workers.dev';
const OFFICIAL_REPO = 'vihaan2012-cmyk/a380-for-x-plane-12-based-on-the-fbw-a380';

const mirroredReleases = async (owner: string, repo: string): Promise<GithubApiRelease[] | null> => {
  if (`${owner}/${repo}`.toLowerCase() !== OFFICIAL_REPO) {
    return null;
  }
  try {
    const response = await fetch(`${MIRROR}/releases.json`);
    return response.ok ? ((await response.json()) as GithubApiRelease[]) : null;
  } catch {
    return null;
  }
};

export const getGithubReleases = async (
  owner: string,
  repo: string,
  includePreReleases = false,
  skip = 0,
  take = 5,
): Promise<GithubRelease[]> => {
  const perPage = Math.max(take, 1);
  const page = Math.floor(skip / perPage) + 1;
  const mirrored = await mirroredReleases(owner, repo);
  let releases: GithubApiRelease[];
  if (mirrored) {
    releases = mirrored.slice((page - 1) * perPage, page * perPage);
  } else {
    const response = await fetch(
      `https://api.github.com/repos/${owner}/${repo}/releases?per_page=${perPage}&page=${page}`,
      {
        headers: { Accept: 'application/vnd.github+json' },
      },
    );

    if (!response.ok) {
      throw new Error(`GitHub releases for ${owner}/${repo}: ${response.status}`);
    }

    releases = (await response.json()) as GithubApiRelease[];
  }

  return releases
    .filter((release) => !release.draft && (includePreReleases || !release.prerelease))
    .map((release) => ({
      name: release.name || release.tag_name,
      publishedAt: new Date(release.published_at),
      htmlUrl: release.html_url,
      body: release.body ?? '',
    }));
};
