import Image from 'next/legacy/image';
import { useEffect, useState } from 'react';
import Section from '../../components/Utils/Section';
import { fetchInsightData } from '../../hooks/fetchInsightData';

const Statistic = (props: { value: string, label: string }) => (
    <div>
        <h2>{props.value}</h2>
        <p className="text-sm">{props.label}</p>
    </div>
);
const Insights = () => {
    const [downloads, setDownloads] = useState('0');
    const [commitCount, setCommitCount] = useState('0');
    const [contributorCount, setContributorCount] = useState('0');

    useEffect(() => {
        fetchInsightData().then((res) => {
            setDownloads(res.downloads);
            setCommitCount(res.commitCount);
            setContributorCount(res.contributorCount);
        });
    }, []);

    return (
        <Section theme="light" className="relative flex flex-col py-0 xl:flex-row-reverse">
            <div className="grow flex flex-col items-center justify-center py-20">
                <div className="grid gap-y-4 px-4 text-center lg:text-left lg:px-16 2xl:px-28">
                    <div className="flex flex-col max-lg:items-center">
                        <div className="flex flex-col flex-wrap items-center gap-4 lg:flex-row">
                            <Image src="/svg/tail/tail.svg" width={40} height={40} />

                            <h2>Community Insights</h2>
                        </div>

                        <p className="max-w-prose max-lg:text-center">
                            Built in the open: every change is on GitHub, and testers fly each build before it ships.
                        </p>
                    </div>

                    <div className="flex flex-col justify-center xl:max-w-3xl">
                        <ul className="grid grid-cols-2 gap-20 py-2 lg:grid-cols-4">
                            <Statistic value={downloads} label="Downloads" />
                            <Statistic value={commitCount} label="Commits" />
                            <Statistic value={contributorCount} label="Contributors" />
                            <Statistic value="32" label="Liveries" />
                        </ul>

                        <hr className="my-6" />
                        <p className="max-w-prose max-lg:text-center">
                            Want to help, or found a bug? Everything happens on
                            {' '}
                            <a className="underline" href="https://github.com/Vihaan2012-cmyk/A380-For-X-Plane-12-Based-on-The-FBW-A380">GitHub</a>
                            .
                        </p>
                    </div>

                </div>
            </div>

            <div className="relative z-0 md:min-w-[600px] max-xl:h-96 grow-[3]">
                <Image src="/img/a380x/gallery-15.webp" layout="fill" objectFit="cover" alt="The A380 in X-Plane" />
            </div>
        </Section>
    );
};

export default Insights;
