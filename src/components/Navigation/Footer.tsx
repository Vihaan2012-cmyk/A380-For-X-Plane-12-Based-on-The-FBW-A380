import Image from 'next/legacy/image';
import Link from 'next/link';
import { ReactNode } from 'react';
import Container from '../Utils/Container';
import Section from '../Utils/Section';
import { links } from '../../constants/links';

const NavWrapper = (props: { label: string, children: ReactNode }) => (
    <div className="grid">
        <p className="text-dark/75">{props.label}</p>
        <ul>
            {props.children}
        </ul>
    </div>
);

const NavItem = (props: {label: string, href: string}) => (
    <li>
        <Link href={props.href}>
            <p className="hover:font-medium hover:underline min-w-24">{props.label}</p>
        </Link>
    </li>
);

const Footer = () => (
    <footer>
        <Section theme="light" className="pb-0">
            <Container>
                <div className="text-md justify-center py-4">
                    <div className="flex flex-col justify-between lg:flex-row">
                        <div className="my-4">
                            <div className="lg:mb-4">
                                <Image src="/svg/tail/tail.svg" alt="A380 for X-Plane" width={50} height={50} />
                            </div>
                            <h4>Get in touch</h4>
                            <a href={links.issues}>
                                <p className="font-semibold">Open an issue on GitHub</p>
                            </a>
                        </div>

                        <div className="grid grid-cols-3 items-start gap-x-32 gap-y-5">
                            <NavWrapper label="Project">
                                <NavItem label="A380" href="/projects/a380x" />
                                <NavItem label="Installer" href="/downloads" />
                                <NavItem label="Releases" href={links.releases} />
                            </NavWrapper>

                            <NavWrapper label="Menu">
                                <NavItem label="Projects" href="/projects" />
                                <NavItem label="FAQ" href="/faq" />
                                <NavItem label="Licenses" href="/licenses" />
                            </NavWrapper>

                            <NavWrapper label="Community">
                                <NavItem label="GitHub" href={links.github} />
                                <NavItem label="Report a bug" href={links.issues} />
                            </NavWrapper>
                        </div>
                    </div>

                    <div className="top-4 grid items-center justify-center gap-4 py-8 text-center lg:grid-cols-2 lg:text-left">
                        <span className="flex gap-8 underline underline-offset-4">
                            <a href={links.github} target="_blank" rel="noreferrer">Source Code</a>
                            <a href={links.flybywireWebsite} target="_blank" rel="noreferrer">Website based on FlyByWire&apos;s (AGPL-3.0)</a>
                        </span>

                        <p className="text-sm text-dark/50 lg:text-right">
                            An independent port of the FlyByWire A380X. Not made, endorsed or supported by FlyByWire Simulations,
                            Laminar Research or Airbus.
                        </p>

                        <p className=" text-sm text-dark/50">
                            &copy; The A380 for X-Plane contributors 2025-
                            {new Date().getFullYear()}
                        </p>
                    </div>
                </div>
            </Container>
        </Section>
    </footer>
);

export default Footer;
